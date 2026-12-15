# Vivado: write a bitstream from a reconstructed (interchange/RapidWright) DCP, for the
# sta-fidelity gate (sta_fidelity.sh). The resulting bitstream's canonical FASM (prjxray
# bit2fasm) is compared with nextpnr's own bitstream's — we want the configured-bits
# comparison, not a signoff-clean bitstream, so repairs below are minimal and
# CONDITIONAL: a healthy DCP passes through untouched.
# NEVER invent or delete logic: any net/pin this script touches is recorded in the
# repairs JSON sidecar (arg 3) and accounted in sta_fidelity_verdict.py (every subset
# with its denominator, every exclusion named and counted). We deliberately do NOT
# opt_design, which would perturb nextpnr's exact placement+routing.
#   args: <dcp> <out.bit> [<repairs.json>] [<wemux-we-tiles (space-separated)>]
#
# The LUTRAM-dialect repair preamble (gaps A+B, found by probing open_checkpoint):
#   R1 (gap B)  SLICEM WEMUX=WE: Vivado's open_checkpoint site router re-derives
#       WEMUX:CE whenever the CE site pin is free (its packer default), orphaning the
#       fixed route's WE-pin branch and making the leaf WE pins unroutable (the CE node
#       is congested by other fixed routes). Site pips are read-only in TCL (IS_USED,
#       even under MANUAL_ROUTING — probed), so where WEMUX:WE did not survive we
#       DISCONNECT the leaf WE pins: the macro's config bits and the net's routing
#       (incl. the WE-pin branch) stay byte-faithful; only the netlist connection is
#       dropped, and it is named in the sidecar.
#   R2 (gap A+)  const-net (POWER/GROUND) pins whose site-pin node the net's fixed
#       route does NOT reach: ties invented by fasm2bels/Vivado netlist semantics
#       (partial-width RAM32M unused-port RADR/DI VCC ties, BRAM REGCLK defaults,
#       DSP default ties) — silicon leaves those muxes at their zero-bit default.
#       Disconnect them (macro-boundary + leaf for RAM32M). Zero bit impact except
#       ties nextpnr DID configure but RapidWright's XDEF lost (those show up NAMED
#       in the verdict's missing lines).
#   R3  pinless const-net site-pin attachments with no routing: disconnect (none
#       observed on this design — probe found 0 pinless attachments).
#   R4  DSP48 CLK pins: nextpnr ties an unregistered DSP's CLK to GND (bits agree in
#       both canonical FASMs) but the netlist keeps CLK on the clock net -> CONFLICTS.
#       Reassign the pin to the const net that owns the routing.
# GLOBAL_LOGIC0/1 routes are otherwise kept VERBATIM: stripping them (the old
# blanket broken-net guard) let route_design rebuild the whole GND/VCC distribution
# and produced a 43k-line FASM diff ("confetti").
set dcp [lindex $argv 0]
set out [lindex $argv 1]
set repairs_json [lindex $argv 2]
set wemux_we_tiles [lindex $argv 3]
open_checkpoint $dcp
# The RapidWright-imported routing arrives LOCKED: without this, set_property ROUTE
# reports OK but silently merges instead of replacing (probes v6/v7).
lock_design -unlock -level routing

# ---- repair bookkeeping (dumped as JSON at the end) -------------------------------
set rep(wemux_preserved) {}
set rep(wemux_fallback_sites) {}
set rep(wemux_fallback_pins) {}
set rep(const_tie_pins) {}
set rep(pinless_sitepins_disconnected) {}
set rep(pinless_sitepins_kept_routed) {}
set rep(pinless_sitepins_failed) {}
set rep(pin_reassigned) {}
set rep(removed_pips) {}
set rep(dsp_clk_pins_disconnected) {}
set rep(router_added_pips) {}
set rep(router_inserted_cells) {}
set rep(stripped_broken_nets) {}
set rep(undriven_removed) {}
set rep(driverless_removed) {}
set rep(bram36_unread_ports) {}

# ---- observation, before any repair: RAMB36 read ports nothing reads ----------------
# A RAMB36 port whose read data (DO<x>DO/DOP<x>DOP) and CASCADEOUT<x> drive no load and
# which is not cascaded (RAM_EXTENSION_<x> NONE or unset) has an inert read width. Recorded as "<tile>:<A|B>"
# so the verdict can name the width bits Vivado writes for it (BRAM36_READ_WIDTH_<x>_1)
# with this evidence instead of assuming the port is unused.
foreach c [get_cells -quiet -hierarchical -filter {REF_NAME == RAMB36E1}] {
  set tile [get_tiles -quiet -of [get_sites -quiet -of $c]]
  foreach ab {A B} {
    # fasm2bels leaves RAM_EXTENSION unset (empty) on uncascaded RAMB36s
    set ext [get_property -quiet RAM_EXTENSION_$ab $c]
    if {$ext ne "" && $ext ne "NONE"} { continue }
    set read 0
    foreach p [get_pins -quiet -of $c -filter "DIRECTION == OUT && (REF_PIN_NAME =~ DO${ab}DO* || REF_PIN_NAME =~ DOP${ab}DOP* || REF_PIN_NAME == CASCADEOUT${ab})"] {
      set n [get_nets -quiet -of $p]
      if {$n ne "" && [llength [get_pins -quiet -leaf -of $n -filter {DIRECTION == IN}]] > 0} {
        set read 1
        break
      }
    }
    if {!$read && $tile ne ""} { lappend rep(bram36_unread_ports) "$tile:$ab" }
  }
}
puts "BRAM36_UNREAD_PORTS [llength $rep(bram36_unread_ports)]"

proc jstr {s} { return "\"[string map {\\ \\\\ \" \\\"} $s]\"" }
proc jlist {lst} {
  set items {}
  foreach e $lst { lappend items [jstr $e] }
  return "\[[join $items ,]\]"
}

# prune_target_hit / prune_route_str: token-level surgery on a ROUTE string (NOT
# Tcl-list recursion — list parsing strips the braces of single-wire branch groups,
# silently changing route grammar). Removes each TERMINAL occurrence of a target
# (next token must be "}": a branch leaf), then the contiguous run of wires that fed
# only that leaf (back to the enclosing fork), collapses emptied "{ }" groups, and
# UNWRAPS groups left ending in a subgroup ("{ A { B .. } }" -> "{ A B .. }": Vivado's
# walker requires a group to end with a wire; semantically identical).
# Each target is a 1- or 2-token glob spec: "LEAF" or "FEEDER LEAF" — the 2-token form
# disambiguates leaves whose bare wire name repeats across tiles (signal-net ROUTE
# strings use bare wire names; physical const nets use TILE/WIRE names).
proc prune_target_hit {toks i targets} {
  set t [lindex $toks $i]
  foreach spec $targets {
    if {[llength $spec] == 1} {
      if {[string match [lindex $spec 0] $t]} { return 1 }
    } elseif {[llength $spec] == 2} {
      if {[string match [lindex $spec 1] $t] && $i > 0 &&
          [string match [lindex $spec 0] [lindex $toks [expr {$i - 1}]]]} { return 1 }
    }
  }
  return 0
}
proc prune_route_str {routeStr targets changedVar} {
  upvar $changedVar changed
  set toks [regexp -all -inline {\{|\}|[^\s\{\}]+} $routeStr]
  set i 0
  while {$i < [llength $toks]} {
    if {[prune_target_hit $toks $i $targets]} {
      if {$i + 1 < [llength $toks] && [lindex $toks [expr {$i + 1}]] eq "\}"} {
        set j [expr {$i - 1}]
        while {$j >= 0} {
          set p [lindex $toks $j]
          if {$p eq "\{" || $p eq "\}"} { break }
          incr j -1
        }
        set toks [lreplace $toks [expr {$j + 1}] $i]
        set changed 1
        set i [expr {$j + 1}]
        continue
      } else {
        puts "  prune WARN: target [lindex $toks $i] found NON-terminal in route; left untouched"
      }
    }
    incr i
  }
  set again 1
  while {$again} {
    set again 0
    for {set i 0} {$i < [llength $toks] - 1} {incr i} {
      if {[lindex $toks $i] eq "\{" && [lindex $toks [expr {$i + 1}]] eq "\}"} {
        set toks [lreplace $toks $i [expr {$i + 1}]]
        set again 1
        break
      }
    }
  }
  set again 1
  while {$again} {
    set again 0
    for {set i 0} {$i < [llength $toks] - 1} {incr i} {
      if {[lindex $toks $i] eq "\}" && [lindex $toks [expr {$i + 1}]] eq "\}"} {
        set depth 0
        set k $i
        while {$k >= 0} {
          set tk [lindex $toks $k]
          if {$tk eq "\}"} { incr depth }
          if {$tk eq "\{"} { incr depth -1; if {$depth == 0} { break } }
          incr k -1
        }
        if {$k >= 0} {
          set toks [lreplace $toks $i $i]
          set toks [lreplace $toks $k $k]
          set again 1
          break
        }
      }
    }
  }
  return [join $toks " "]
}

# prune_net_route: apply a branch prune to a net's PHYSICAL route. Operates on the
# PARENT net (a child alias's ROUTE is a read-through view — probe v6), and uses
# unroute + set (a plain set_property ROUTE merges instead of replacing). Records the
# EXACT removed pips (1:1 with FASM lines) in rep(removed_pips), tagged.
proc prune_net_route {netname targets tag} {
  global rep
  set n [get_nets -quiet $netname]
  if {[llength $n] != 1} { puts "  prune($tag): net $netname not found"; return 0 }
  set parent [get_property -quiet PARENT $n]
  if {$parent ne "" && $parent ne $netname} { set n [get_nets -quiet $parent] }
  set r [get_property -quiet ROUTE $n]
  if {$r eq "" || $r eq "{}"} { return 0 }
  set changed 0
  set pruned [prune_route_str $r $targets changed]
  if {!$changed} { return 0 }
  array unset pipmap
  foreach p [get_pips -quiet -of_objects $n] { set pipmap($p) 1 }
  set wasfixed [get_property -quiet IS_ROUTE_FIXED $n]
  set_property IS_ROUTE_FIXED 0 $n
  if {[catch {route_design -unroute -nets $n} m]} {
    puts "  prune($tag) UNROUTE FAILED $n : [lindex [split $m \n] 0]"
    return 0
  }
  if {[catch {set_property ROUTE $pruned $n} m]} {
    puts "  prune($tag) SET FAILED $n : [lindex [split $m \n] 0]"
    return 0
  }
  if {$wasfixed ne "" && $wasfixed} { set_property IS_ROUTE_FIXED 1 $n }
  set removed {}
  foreach p [get_pips -quiet -of_objects $n] { catch {unset pipmap($p)} }
  foreach p [array names pipmap] { lappend removed $p }
  foreach p $removed { lappend rep(removed_pips) "$tag: $p" }
  puts "  prune($tag) OK on $n; removed pips: $removed"
  return 1
}

# ---- R0: the DSP CLK GND-tie cluster (follow-up; probes v5-v8) ------------
# nextpnr ties an unregistered DSP48's CLK to GND: INT CLK_L0<-FAN_BOUNCE5 carries real
# bits that AGREE in both canonical FASMs. But the reconstruction cannot express it in
# Vivado's model: the const rails end up with a site-pin ownership conflict at every
# such DSP CLK (plus phantom VCC terms on GLOBAL_LOGIC1 that are the router's
# unroutable "VCCTerm" pins), and bitgen's RTSTAT-5/6/9 elevations are factory-
# unwaivable. Excise the cluster from THIS COPY: prune the rails' CLK branches (each
# removed pip is recorded — the verdict names the FASM lines this costs), disconnect
# the orphaned DSP CLK cell pins, and shed the phantom terms by unroute+re-set of the
# rails' own routes (the only TCL handle on them — probe v8).
set clk_targets [list [list "*/DSP_0_CLK"] [list "*/DSP_1_CLK"]]
foreach gl {GLOBAL_LOGIC0 GLOBAL_LOGIC1} {
  prune_net_route $gl $clk_targets "dsp_clk_$gl"
}
foreach lp [get_pins -quiet -of_objects [get_cells -quiet -hierarchical -filter {REF_NAME == DSP48E1}] -filter {REF_PIN_NAME == CLK}] {
  set n [get_nets -quiet -of_objects $lp]
  if {[llength $n] != 1} { continue }
  set t [get_property -quiet TYPE $n]
  if {$t ne "POWER" && $t ne "GROUND"} { continue }   ;# a REAL clock stays untouched
  if {[catch {disconnect_net -net $n -objects $lp} m]} {
    puts "  R0 disconnect FAILED $lp : $m"
  } else {
    puts "  R0 disconnected const-tied DSP CLK pin $lp (was $n)"
    lappend rep(dsp_clk_pins_disconnected) "$lp (was $n)"
  }
}
# shed the phantom site-pin terms (invisible to get_pins/get_site_pins) by
# unroute + re-set of the SAME route
foreach gl {GLOBAL_LOGIC0 GLOBAL_LOGIC1} {
  set n [get_nets -quiet $gl]
  if {[llength $n] != 1} { continue }
  set r [get_property -quiet ROUTE $n]
  if {$r eq "" || $r eq "{}"} { continue }
  array unset pipmap
  foreach p [get_pips -quiet -of_objects $n] { set pipmap($p) 1 }
  set wasfixed [get_property -quiet IS_ROUTE_FIXED $n]
  set_property IS_ROUTE_FIXED 0 $n
  if {[catch {route_design -unroute -nets $n} m]} {
    puts "  R0 term-shed UNROUTE FAILED $gl : [lindex [split $m \n] 0]"
  } elseif {[catch {set_property ROUTE $r $n} m]} {
    puts "  R0 term-shed SET FAILED $gl : [lindex [split $m \n] 0]"
  } else {
    # the re-set validator can silently drop dialect arcs — record any pip lost so
    # the verdict can NAME the FASM lines
    foreach p [get_pips -quiet -of_objects $n] { catch {unset pipmap($p)} }
    set lost [array names pipmap]
    puts "  R0 term-shed OK $gl (pips lost in round-trip: [llength $lost])"
    foreach p $lost { lappend rep(removed_pips) "term_shed_$gl: $p" }
  }
  if {$wasfixed ne "" && $wasfixed} { set_property IS_ROUTE_FIXED 1 $n }
}

# ---- R1: WEMUX=WE sites (ground truth = bind.fasm, tiles passed by the gate) ------
set wemux_prune_candidates {}
foreach tile $wemux_we_tiles {
  set site [get_sites -quiet -of_objects [get_tiles -quiet $tile] -filter {SITE_TYPE == SLICEM}]
  if {[llength $site] != 1} { puts "R1 WARN: no unique SLICEM for tile $tile"; continue }
  set spWE [get_site_pips -quiet -of_objects $site -filter "NAME == $site/WEMUX:WE"]
  if {[llength $spWE] == 1 && [get_property IS_USED $spWE]} {
    puts "R1 OK: $tile / $site WEMUX:WE preserved"
    lappend rep(wemux_preserved) "$site"
    continue
  }
  # WEMUX:WE lost (Vivado re-derived CE): site pips are read-only -> surgical fallback:
  # disconnect the leaf WE pins so route_design has nothing unroutable; the macro's
  # bits and (if bitgen tolerates the antenna) the net's WE-pin route branch survive.
  puts "R1 FALLBACK: $tile / $site WEMUX:WE lost, disconnecting leaf WE pins"
  lappend rep(wemux_fallback_sites) "$site ($tile)"
  foreach c [get_cells -quiet -hierarchical -filter "LOC == $site && IS_PRIMITIVE"] {
    foreach p [get_pins -quiet -of_objects $c -filter {REF_PIN_NAME == WE}] {
      set n [get_nets -quiet -of_objects $p]
      if {[llength $n] == 0} { continue }
      # remember the WE-distribution net + tile: if bitgen rejects the leftover
      # antenna (RTSTAT-5), the retry prunes this branch from this net. The
      # macro-internal ".../RAM32M/WE" segment carries no inter-site route — the
      # top-level distribution net (the macro pin's net) is the prune candidate.
      set cand "$n|$tile"
      if {![string match "*RAM32M/WE" $n] && [lsearch -exact $wemux_prune_candidates $cand] < 0} {
        lappend wemux_prune_candidates $cand
      }
      if {[catch {disconnect_net -net $n -objects $p} m]} {
        puts "  R1 disconnect FAILED $p : $m"
      } else {
        puts "  R1 disconnected $p (net $n)"
        lappend rep(wemux_fallback_pins) "$p"
      }
    }
  }
}
# R1b: prune the now-antenna WE-pin branch (bitgen's RTSTAT-5 elevation is factory-
# unwaivable, so it cannot stay). The removed pips are recorded — the verdict names
# the (2) real-bit FASM lines this costs. Signal-net ROUTE strings use BARE wire
# names, so the WE leaf is disambiguated by its tile-flavored FAN feeder.
foreach cand $wemux_prune_candidates {
  lassign [split $cand |] netname tile
  if {[string match CLBLM_L_* $tile]} { set feeder FAN_L4 } else { set feeder FAN4 }
  prune_net_route $netname \
    [list [list "$tile/CLBLM_M_WE"] [list $feeder CLBLM_M_WE]] "wemux_we_antenna_$tile"
}

# ---- R2: const-tied pins the fixed route cannot legally reach ----------------------
# For POWER/GROUND nets the fixed route imported from nextpnr's FASM is the truth.
# Uncovered const pins split in two classes (run-3 + canonical-FASM evidence):
#   * IMUX-class (LUT/BRAM data+address inputs): VCC_WIRE->IMUX tie pips are canonical-
#     INVISIBLE (1112 in bind.fasm, 0 in bit2fasm --canonical) -> LEAVE CONNECTED and
#     let route_design tie them; zero diff impact, and no orphaned macro-internal nets
#     (disconnecting RAM32M ADDR boundary pins orphaned their internal nets ->
#     Route 35-13 hard error, runs 2-3).
#   * BYP-class site pins ([ABCD]X) on a POWER net: architecturally unroutable for VCC
#     -> DISCONNECT (macro boundary + leaf for RAM32M DI[P][1]; the single-
#     leaf DI internal nets do not trip Route 35-13).
#   * top-level primitive pins (BRAM REGCLK / DSP default-tie dialect): disconnect —
#     safest (some sit on nodes blocked by the GND fixed route = unroutable VCCTerms),
#     zero orphan risk. Ties nextpnr DID configure but RapidWright's XDEF lost show up
#     NAMED in the verdict's missing lines (the known DSP_GND_L residue class).
foreach n [get_nets -quiet -filter {TYPE == POWER || TYPE == GROUND}] {
  set r [get_property -quiet ROUTE $n]
  if {$r eq "" || $r eq "{}"} { continue }
  array unset covmap
  foreach nd [get_nodes -quiet -of_objects $n] { set covmap($nd) 1 }
  set macro_pins_to_drop {}
  array unset leafmap
  foreach p [get_pins -quiet -of_objects $n -leaf -filter {DIRECTION == IN}] {
    set sps [get_site_pins -quiet -of_objects $p]
    if {[llength $sps] == 0} { continue }
    set covered 0
    foreach sp $sps {
      if {[catch {set nd [get_nodes -quiet -of_objects $sp]}]} { continue }
      if {[llength $nd] == 1 && [info exists covmap($nd)]} { set covered 1; break }
    }
    if {$covered} { continue }   ;# real routed tie — keep
    set c [get_cells -quiet -of_objects $p]
    set parent [get_property -quiet PARENT $c]
    if {$parent eq ""} {
      if {[catch {disconnect_net -net $n -objects $p} m]} {
        puts "  R2 disconnect FAILED $p : $m"
      } else {
        puts "  R2 disconnected $p (uncovered const tie, primitive)"
        lappend rep(const_tie_pins) "$p"
      }
      continue
    }
    # macro-internal leaf: only the BYP-class ([ABCD]X site pin) VCC ties must go
    set is_byp 0
    foreach sp $sps { if {[regexp {/[ABCD]X$} $sp]} { set is_byp 1; break } }
    if {!$is_byp || [get_property -quiet TYPE $n] ne "POWER"} { continue }
    if {[get_property -quiet REF_NAME [get_cells -quiet $parent]] ne "RAM32M"} {
      puts "  R2 WARN: uncovered BYP-class const pin $p inside non-RAM32M macro $parent — left connected"
      continue
    }
    set inst [lindex [split $c /] end]
    set pinname [get_property -quiet REF_PIN_NAME $p]
    set port [string index $inst 3]
    if {$pinname ne "I"} { puts "  R2 WARN: unexpected BYP-class RAM32M pin $p"; continue }
    if {[string match *_D1 $inst]} { set mp "$parent/DI$port\[1\]" } else { set mp "$parent/DI$port\[0\]" }
    if {[lsearch -exact $macro_pins_to_drop $mp] < 0} { lappend macro_pins_to_drop $mp }
    lappend leafmap($mp) $p
  }
  foreach mpn $macro_pins_to_drop {
    set mp [get_pins -quiet $mpn]
    if {[llength $mp] != 1} { puts "  R2 WARN: macro pin $mpn not found"; continue }
    set mn [get_nets -quiet -of_objects $mp]
    set mt [get_property -quiet TYPE $mn]
    if {[llength $mn] != 1 || ($mt ne "POWER" && $mt ne "GROUND")} {
      puts "  R2 WARN: macro pin $mpn not const-tied — skipped"
      continue
    }
    if {[catch {disconnect_net -net $mn -objects $mp} m]} {
      puts "  R2 macro disconnect FAILED $mpn : $m"
      continue
    }
    puts "  R2 disconnected macro pin $mpn (uncovered BYP-class VCC tie)"
    lappend rep(const_tie_pins) "$mpn"
    foreach lp $leafmap($mpn) {
      set ln [get_nets -quiet -of_objects $lp]
      if {[llength $ln] != 1} { continue }
      if {[catch {disconnect_net -net $ln -objects $lp} m]} {
        puts "  R2 leaf disconnect FAILED $lp : $m"
      }
    }
  }
}

# ---- R3 + R4 over the physical const nets -----------------------------------------

foreach n [get_nets -quiet -filter {TYPE == POWER || TYPE == GROUND}] {
  set r [get_property -quiet ROUTE $n]
  if {$r eq "" || $r eq "{}"} { continue }
  array unset covmap
  foreach nd [get_nodes -quiet -of_objects $n] { set covmap($nd) 1 }
  foreach sp [get_site_pins -quiet -of_objects $n] {
    if {[catch {set lps [get_pins -quiet -of_objects $sp]}]} { continue }
    if {[catch {set nd [get_nodes -quiet -of_objects $sp]}]} { continue }
    set covered [expr {[llength $nd] == 1 && [info exists covmap($nd)]}]
    if {[llength $lps] == 0} {
      # pinless attachment — drop if unrouted
      if {$covered} {
        lappend rep(pinless_sitepins_kept_routed) "$sp"
      } elseif {[catch {disconnect_net -net $n -objects $sp} m]} {
        puts "  R3 disconnect FAILED $sp : $m"
        lappend rep(pinless_sitepins_failed) "$sp"
      } else {
        lappend rep(pinless_sitepins_disconnected) "$sp"
      }
      continue
    }
    if {$covered} { continue }
    # MISMATCHED attachment: this const net claims the site pin, the cell pin behind
    # it belongs to another net, and this net's route never reaches the node (the
    # BRAM REGCLK dialect — fasm2bels ties the REGCLK site pin to VCC while the cell
    # pin sits elsewhere). The router treats these as VCC/GND terms and dies on the
    # unroutable ones (run-4: 3 VCCTerm nodes blocked by the GND fixed route).
    # Stale by construction -> disconnect; zero bit impact (no route existed).
    set mismatch 1
    foreach lp $lps {
      if {[string equal [get_nets -quiet -of_objects $lp] $n]} { set mismatch 0; break }
    }
    if {!$mismatch} { continue }   ;# own-net uncovered pins are R2's business
    if {[catch {disconnect_net -net $n -objects $sp} m]} {
      puts "  R3 mismatched-attachment disconnect FAILED $sp : $m"
      lappend rep(pinless_sitepins_failed) "$sp (mismatched)"
    } else {
      puts "  R3 disconnected mismatched uncovered attachment $sp from $n"
      lappend rep(pinless_sitepins_disconnected) "$sp (mismatched)"
    }
  }
}
# R4: pinless const ALIAS nets (xlnx_opt_*) carrying DUPLICATE copies of the GLOBAL
# rails' fixed routes (run-3/4 evidence: every alias "covers" the DSP CLK node GL0
# routes and owns the pins for; Vivado flags the duplicate claims as CONFLICTS, and
# the copies' dangling stub branches are the unroutable VCCTerm pins of run-4).
# Erase the copies: every real pin + bit stays owned by GLOBAL_LOGIC0/1. Any node a
# copy covered that the rails do NOT is recorded — if it carried real nextpnr bits
# the verdict's missing lines will NAME it.
array unset railmap
foreach gl {GLOBAL_LOGIC0 GLOBAL_LOGIC1} {
  foreach nd [get_nodes -quiet -of_objects [get_nets -quiet $gl]] { set railmap($nd) 1 }
}
foreach n [get_nets -quiet -filter {TYPE == POWER || TYPE == GROUND}] {
  if {$n eq "GLOBAL_LOGIC0" || $n eq "GLOBAL_LOGIC1"} { continue }
  set r [get_property -quiet ROUTE $n]
  if {$r eq "" || $r eq "{}"} { continue }
  # each alias owns a single leaf pin (run-6 evidence); its site-pin node is covered
  # by the rail's route (the alias carries a duplicate copy). Move the pin(s) to the
  # same-rail GLOBAL net, then erase the orphaned copy.
  set gl [expr {[get_property -quiet TYPE $n] eq "POWER" ? "GLOBAL_LOGIC1" : "GLOBAL_LOGIC0"}]
  set gln [get_nets -quiet $gl]
  set moved 1
  foreach lp [get_pins -quiet -of_objects $n -leaf] {
    set sp [get_site_pins -quiet -of_objects $lp]
    set nd ""
    if {[llength $sp] == 1} { catch {set nd [get_nodes -quiet -of_objects $sp]} }
    set covered [expr {[llength $nd] == 1 && [info exists railmap($nd)]}]
    if {[catch {disconnect_net -net $n -objects $lp} m]} {
      puts "  R4 alias pin move FAILED (disconnect) $lp : $m"
      set moved 0
      continue
    }
    if {[catch {connect_net -net $gln -objects $lp} m]} {
      puts "  R4 alias pin move FAILED (connect) $lp : $m"
      set moved 0
      continue
    }
    puts "  R4 moved alias pin $lp : $n -> $gl (rail covers node: $covered)"
    lappend rep(pin_reassigned) "moved $lp: $n -> $gl (covered=$covered)"
  }
  if {!$moved} { continue }
  if {[llength [get_ports -quiet -of_objects $n]] > 0} {
    puts "  R4 WARN: const alias $n has ports — route copy left alone"
    continue
  }
  set nonrail {}
  foreach nd [get_nodes -quiet -of_objects $n] {
    if {![info exists railmap($nd)]} { lappend nonrail $nd }
  }
  set wasfixed [get_property -quiet IS_ROUTE_FIXED $n]
  set_property IS_ROUTE_FIXED 0 $n
  if {[catch {set_property ROUTE {} $n} m]} {
    puts "  R4 alias route erase FAILED $n : $m"
    if {$wasfixed ne "" && $wasfixed} { set_property IS_ROUTE_FIXED 1 $n }
    continue
  }
  puts "  R4 erased duplicate route copy of const alias $n (non-rail nodes: [llength $nonrail])"
  lappend rep(pin_reassigned) "erased alias route: $n (non-rail nodes: $nonrail)"
  foreach nd $nonrail {
    foreach w [get_wires -quiet -of_objects [get_nodes -quiet $nd]] { lappend rep(removed_pips) "alias_nonrail_node: $w" }
  }
}
puts "R3 pinless site pins: disconnected=[llength $rep(pinless_sitepins_disconnected)] kept_routed=[llength $rep(pinless_sitepins_kept_routed)] failed=[llength $rep(pinless_sitepins_failed)]"
puts "R4 alias route erases: [llength $rep(pin_reassigned)]"

# ---- legacy conditional guards (each comment records a disaster) -------------------
# Driverless nets (e.g. a BUFGCTRL's unused second clock input I1 — a don't-care pin
# nextpnr never routes). RTSTAT-4 is a hard bitgen gate that cannot be waived by
# severity, so REMOVE them instead of tying them (a tie would add routing nextpnr's
# bitstream does not have => a false divergence in the FASM comparison).
set driverless [get_nets -quiet -filter {ROUTE_STATUS == NODRIVER}]
puts "REMOVING_DRIVERLESS_NETS [llength $driverless] : $driverless"
foreach n $driverless { lappend rep(driverless_removed) "$n" }
if {[llength $driverless] > 0} { remove_net $driverless }
# ...and the ones NODRIVER misses (unrouted don't-cares like the BUFGCTRL I1 pins):
# no driving pin, no driving port, not a constant net, AND CARRYING NO ROUTING — const
# tie stubs are pin-less but routed, and their tie PIPs are real configured bits (a
# routeless test keeps them; without it this sweep once deleted 8k tie nets and turned
# the FASM diff into confetti). NDRV-1 on the true don't-cares hard-gates the
# route_design below (its pre-route DRC ignores severity waivers).
set undriven {}
foreach n [get_nets -hierarchical -quiet -filter {TYPE != POWER && TYPE != GROUND}] {
  set r [get_property -quiet ROUTE $n]
  if {$r ne "" && $r ne "{}"} { continue }
  set pins [get_pins -of_objects $n -quiet]
  # zero-pin shells (const-net aliases in newer RapidWright conversions) are invisible
  # to NDRV — leave them; removing them once disconnected the whole GND/VCC
  # distribution and route_design rebuilt it from scratch (43k-line FASM confetti).
  if {[llength $pins] == 0} { continue }
  if {[llength [get_pins -of_objects $n -quiet -filter {DIRECTION == OUT}]] == 0 &&
      [llength [get_ports -of_objects $n -quiet -filter {DIRECTION == IN}]] == 0} {
    lappend undriven $n
  }
}
puts "REMOVING_UNDRIVEN_NETS [llength $undriven] : [lrange $undriven 0 20]"
foreach n $undriven {
  if {[catch {remove_net $n} msg]} { puts "  remove_net $n: $msg" } else { lappend rep(undriven_removed) "$n" }
}

# Broken-status signal nets: NARROWED (follow-up). After the R1/R2/R3/R4
# repairs nothing should be left here; if it is, strip its route so the diff counts
# the loss — but NEVER a POWER/GROUND net (stripping the const distribution is the
# 43k-confetti disaster) and NEVER an ANTENNAS-only net (its extra branch is real
# configured bits that match nextpnr's; e.g. the WEMUX fallback's WE-pin branch).
set broken {}
foreach n [get_nets -hierarchical -quiet -filter {TYPE != POWER && TYPE != GROUND}] {
  set rs [get_property -quiet ROUTE_STATUS $n]
  if {$rs eq "PARTIAL" || $rs eq "CONFLICTS"} { lappend broken $n }
}
puts "STRIPPING_BROKEN_NET_ROUTES [llength $broken] : [lrange $broken 0 40]"
foreach n $broken {
  lappend rep(stripped_broken_nets) "$n"
  set_property IS_ROUTE_FIXED 0 $n
  catch {set_property ROUTE {} $n}
}

# LUTLP-1 false loops: nextpnr legitimately fractures LUTs (O5+O6 sharing inputs) and
# routes a LUT's O6 output back to a shared input that only the O5 fork uses — with O6
# functionally INDEPENDENT of that input (verified: the INIT's two halves over that input
# are identical). fasm2bels reconstructs this real routing faithfully, but Vivado's
# *structural* LUTLP DRC can't see the functional independence and blocks bitgen. Acknowledge
# them so bitgen proceeds; the configured bits are what we compare. (No-op when none exist.)
set allnets [get_nets -hierarchical -quiet]
if {[llength $allnets] > 0} { set_property ALLOW_COMBINATORIAL_LOOPS TRUE $allnets }
# A RapidWright-written DCP arrives fully routed net-by-net but WITHOUT Vivado's
# design-level "routed" state, so bitgen's DRC aborts with RTSTAT-12 "completely
# unrouted" even though report_route_status is clean. route_design -preserve keeps all
# existing routing, completes only what the loader degraded (a handful of device-model
# nodes), and stamps the design state bitgen requires. Its net-level delta is visible in
# the canonical diff like everything else.
puts "ROUTE_STATUS_BEFORE:"
report_route_status
# The full -preserve pass is FORCED: bitgen demands the const rails fully routed
# (RTSTAT-9 is factory-pinned; a scoped route leaves the surviving tie targets —
# BRAM REGCLK terms, DSP tie rows, RAM32M RADR VCC defaults — unrouted, run-12).
# Everything the router ADDS while completing them is snapshotted here and excluded
# BY NAME in the verdict (class router_completed_const_ties): added rail pips map
# 1:1 to FASM lines; router-inserted cells (GND/VCC LUT generators, route-thrus)
# are excluded by their site prefix — those sites are EMPTY on the nextpnr side and
# the exclusion is extra-side only, so it cannot hide a real loss.
array unset cellmap
foreach c [get_cells -quiet -hierarchical] { set cellmap($c) 1 }
array unset railpipmap
foreach gl {GLOBAL_LOGIC0 GLOBAL_LOGIC1} {
  foreach p [get_pips -quiet -of_objects [get_nets -quiet $gl]] { set railpipmap($p) 1 }
}
if {[catch {route_design -preserve} msg]} { puts "  route_design -preserve: $msg" }
foreach gl {GLOBAL_LOGIC0 GLOBAL_LOGIC1} {
  foreach p [get_pips -quiet -of_objects [get_nets -quiet $gl]] {
    if {![info exists railpipmap($p)]} { lappend rep(router_added_pips) "$gl: $p" }
  }
}
foreach c [get_cells -quiet -hierarchical] {
  if {[info exists cellmap($c)]} { continue }
  set site [get_sites -quiet -of_objects $c]
  set prefix ""
  if {[llength $site] == 1} {
    set tile [get_tiles -quiet -of_objects $site]
    set st [get_property -quiet SITE_TYPE $site]
    if {[regexp {SLICE_X(\d+)Y} $site -> sx]} {
      set prefix "$tile.${st}_X[expr {$sx % 2}]."
    } else {
      set prefix "$tile."
    }
  }
  puts "  router inserted cell: $c LOC=$site prefix=$prefix"
  lappend rep(router_inserted_cells) "$c|$prefix"
}
puts "ROUTER_ADDED: pips=[llength $rep(router_added_pips)] cells=[llength $rep(router_inserted_cells)]"
puts "ROUTE_STATUS_AFTER:"
report_route_status

set_property SEVERITY {Warning} [get_drc_checks {NSTD-1}]
set_property SEVERITY {Warning} [get_drc_checks {UCIO-1}]
# NDRV-1 (undriven don't-care pins, no routing) IS severity-waivable, unlike RTSTAT-*.
set_property SEVERITY {Warning} [get_drc_checks {NDRV-1}]
# All remaining DRC-fatal reconstruction dialect (the WE-branch antenna, the DSP CLK
# GND-tie cluster) has been excised above with every removed pip recorded; bitgen runs
# once, no retries. RTSTAT severity downgrades are attempted for the log's sake only
# (bitgen's elevations are factory-pinned).
foreach chk {RTSTAT-1 RTSTAT-2 RTSTAT-5 RTSTAT-6 RTSTAT-9} {
  catch {set_property SEVERITY {Warning} [get_drc_checks $chk]}
}
# REQP-17 must_use_CLK fires on the R0-excised DSP CLK pins. Unlike the RTSTAT class it
# is not factory-pinned; downgrade + waive it for exactly those cells. The DSPs' CLK is
# GND-tied in silicon (registers bypassed) — the config bits are untouched.
if {[llength $rep(dsp_clk_pins_disconnected)] > 0} {
  catch {set_property SEVERITY {Warning} [get_drc_checks REQP-17]}
  if {[catch {create_waiver -type DRC -id REQP-17 -description "fidelity gate: DSP CLK GND-tie dialect excised from the bitgen copy (follow-up); pins named in repairs JSON" -objects [get_cells -quiet -hierarchical -filter {REF_NAME == DSP48E1}]} m]} {
    puts "  waiver REQP-17 not created: [lindex [split $m \n] 0]"
  } else { puts "  waiver REQP-17 created" }
}
# ---- repairs sidecar (before bitgen so a bitgen failure still leaves it) ------------
if {$repairs_json ne ""} {
  set f [open $repairs_json w]
  puts $f "{"
  puts $f "  \"wemux_preserved_sites\": [jlist $rep(wemux_preserved)],"
  puts $f "  \"wemux_fallback_sites\": [jlist $rep(wemux_fallback_sites)],"
  puts $f "  \"wemux_fallback_disconnected_pins\": [jlist $rep(wemux_fallback_pins)],"
  puts $f "  \"const_tie_disconnected_pins\": [jlist $rep(const_tie_pins)],"
  puts $f "  \"pinless_sitepins_disconnected\": [jlist $rep(pinless_sitepins_disconnected)],"
  puts $f "  \"pinless_sitepins_kept_routed\": [jlist $rep(pinless_sitepins_kept_routed)],"
  puts $f "  \"pinless_sitepins_failed\": [jlist $rep(pinless_sitepins_failed)],"
  puts $f "  \"const_alias_repairs\": [jlist $rep(pin_reassigned)],"
  puts $f "  \"dsp_clk_pins_disconnected\": [jlist $rep(dsp_clk_pins_disconnected)],"
  puts $f "  \"removed_pips\": [jlist $rep(removed_pips)],"
  puts $f "  \"router_added_pips\": [jlist $rep(router_added_pips)],"
  puts $f "  \"router_inserted_cells\": [jlist $rep(router_inserted_cells)],"
  puts $f "  \"stripped_broken_nets\": [jlist $rep(stripped_broken_nets)],"
  puts $f "  \"driverless_nets_removed\": [jlist $rep(driverless_removed)],"
  puts $f "  \"undriven_nets_removed\": [jlist $rep(undriven_removed)],"
  puts $f "  \"bram36_unread_ports\": [jlist $rep(bram36_unread_ports)]"
  puts $f "}"
  close $f
  puts "WROTE_REPAIRS_JSON $repairs_json"
}

write_bitstream -force $out
puts "WROTE_BITSTREAM_OK $out"

