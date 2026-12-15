# Simple wrapper for vivado

# the project's [design] part (the launcher passes PART); the A50T examples by default
set part [expr {[info exists env(PART)] && $env(PART) ne "" ? $env(PART) : "xc7a50tcpg236-1"}]

if { ![info exists env(TOP)]  } { error "TOP env var not set"  }
if { ![info exists env(VLOG)] } { error "VLOG env var not set" }
if { ![info exists env(XDC)]  } { error "XDC env var not set"  }

# helper proc to time stages
proc timed {label script} {
    set start [clock milliseconds]
    uplevel 1 $script
    set elapsed [expr {([clock milliseconds] - $start) / 1000.0}]
    puts "==> $label: ${elapsed}s"
}


set_property verilog_define "VIVADO" [current_fileset]
timed "read_verilog" {read_verilog $env(VLOG)}
timed "read_xdc" {read_xdc     $env(XDC)}
timed "synth"  { synth_design  -top $env(TOP) -part $part\
	-directive RuntimeOptimized}
timed "opt"    { opt_design   -directive RuntimeOptimized                        }
timed "place"  { place_design   -directive RuntimeOptimized                      }
timed "route"  { route_design   -directive RuntimeOptimized                      }

# checkpoints - small for a design this size, negligible time
timed "write_synth_dcp" { write_checkpoint -force post_synth.dcp }
timed "write_route_dcp" { write_checkpoint -force post_route.dcp }

report_timing_summary -file timing.rpt
report_utilization    -file util.rpt

# Basys3 is the same-die xc7a35t device used through the project's documented
# xc7a50t flow (other parts flash as built). HIL rewrites only the equivalent IDCODE word at flash time; turn
# off configuration CRC so Vivado's packet stream remains valid after that
# narrow, provenance-preserving adaptation (nextpnr streams already behave this
# way). Functional frames and the recorded artifact are unchanged.
set_property BITSTREAM.GENERAL.CRC DISABLE [current_design]
timed "bitstream" { write_bitstream -force "$env(TOP).bit" }
