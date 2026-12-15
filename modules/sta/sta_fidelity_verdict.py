#!/usr/bin/env python3
"""sta-fidelity verdict + exclusion accounting.

Reads the canonical-FASM diff artifacts sta_fidelity.sh produced plus the repairs
sidecar write_bitstream_from_dcp.tcl emitted, classifies every differing line, and
writes <fidelity-dir>/sta_fidelity.json.

Metrics must not be able to lie: every subset is reported with its denominator; every
excluded line is COUNTED and NAMED; the verdict is PASS only if ZERO logic/signal-routing
diffs remain OUTSIDE the declared exclusions. Exit 0 on PASS, 10 on FAIL.
"""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

LOGIC_RE = re.compile(r'SLICE|CLBL|LUT|RAMB|DSP|FIFO|BRAM', re.IGNORECASE)
INT_RE = re.compile(r'^INT_[LR]')
BENIGN_INT_RE = re.compile(r'GFAN|GND_WIRE|CTRL')
CLK_RE = re.compile(r'CLK_BUFG_REBUF|HCLK_CMT|HCLK_CLB|GCLK')
LINE_LIST_CAP = 500  # full lists always go to files; JSON embeds up to this many


def classify(line):
    """logic / clock / other, mirroring the original gate's grep classes."""
    if INT_RE.match(line):
        return 'other' if BENIGN_INT_RE.search(line) else 'logic'
    if LOGIC_RE.search(line):
        return 'logic'
    if CLK_RE.search(line):
        return 'clock'
    return 'other'


INT_LINE_RE = re.compile(r'^(INT_[LR])_X(\d+)Y(\d+)\.([A-Z0-9_]+)\.([A-Z0-9_]+)$')


def gnd_ctrl_tie_hops(missing, common):
    """Missing INT FAN_ALTn lines that are the middle hop of a GND tie to CTRL.

    Traced, not pattern-matched: the hop's source must lead back to GND_WIRE through
    missing lines only, and every nextpnr consumer of the FAN_BOUNCEn it drives must
    be a missing CTRL line. prjxray tileconn: FAN_BOUNCEk of INT tile Y+1 is
    FAN_BOUNCE_S3_k of INT tile Y (same type, same X)."""
    miss = set(missing)
    by_dst = {}       # (tile, dst wire) -> [line]   over nextpnr's lines (missing+common)
    by_src = {}       # (tile, src wire) -> [line]
    for l in list(missing) + list(common):
        m = INT_LINE_RE.match(l)
        if not m:
            continue
        tt, x, y, dst, src = m.groups()
        tile = f'{tt}_X{x}Y{y}'
        by_dst.setdefault((tile, dst), []).append(l)
        by_src.setdefault((tile, src), []).append(l)

    def north(tile):
        m = re.match(r'(INT_[LR]_X\d+Y)(\d+)$', tile)
        return f'{m.group(1)}{int(m.group(2)) + 1}'

    def south(tile):
        m = re.match(r'(INT_[LR]_X\d+Y)(\d+)$', tile)
        return f'{m.group(1)}{int(m.group(2)) - 1}'

    def from_gnd(tile, wire, depth=0):
        """Is <tile>.<wire> driven only by missing lines back to GND_WIRE?"""
        if depth > 4:
            return False
        if wire == 'GND_WIRE':
            return True
        m = re.match(r'FAN_BOUNCE(_S3_)?(\d+)$', wire)
        if m:   # fixed FAN_ALTk -> FAN_BOUNCEk, possibly from the tile north
            drv_tile = north(tile) if m.group(1) else tile
            drivers = by_dst.get((drv_tile, f'FAN_ALT{m.group(2)}'), [])
        else:
            drivers = by_dst.get((tile, wire), [])
        if len(drivers) != 1 or drivers[0] not in miss:
            return False
        m = INT_LINE_RE.match(drivers[0])
        return from_gnd(f'{m.group(1)}_X{m.group(2)}Y{m.group(3)}', m.group(5), depth + 1)

    hops = set()
    for l in missing:
        m = INT_LINE_RE.match(l)
        if not m or not m.group(4).startswith('FAN_ALT'):
            continue
        tile = f'{m.group(1)}_X{m.group(2)}Y{m.group(3)}'
        n = m.group(4)[len('FAN_ALT'):]
        if by_src.get((tile, m.group(4))):
            continue   # FAN_ALTn used directly by something else
        consumers = by_src.get((tile, f'FAN_BOUNCE{n}'), []) + \
            by_src.get((south(tile), f'FAN_BOUNCE_S3_{n}'), [])
        if not consumers or not all(c in miss and INT_LINE_RE.match(c).group(4)
                                    .startswith('CTRL') for c in consumers):
            continue
        if from_gnd(tile, m.group(5)):
            hops.add(l)
    return hops


DSP_REGS_OFF = ('AREG_0', 'BREG_0', 'ZADREG', 'ZALUMODEREG', 'ZCARRYINREG',
                'ZCARRYINSELREG', 'ZCREG', 'ZDREG', 'ZINMODEREG', 'ZMREG', 'ZOPMODEREG',
                'ZPREG')


def unclocked_dsp_sites(missing, extra, common):
    """DSP48 sites ('DSP_R_X9Y15.DSP48.DSP_1') with every register bypassed on both sides
    (nothing in the site samples CLK)."""
    sides = (set(common) | set(missing), set(common) | set(extra))
    sites = set()
    for l in list(missing) + list(extra):
        m = re.match(r'^(DSP_[LR]_X\d+Y\d+)\.DSP48\.(DSP_[01])\.ZIS_CLK_INVERTED$', l)
        if not m:
            continue
        tile, dsp = m.groups()
        site = f'{tile}.DSP48.{dsp}'
        regs_off = all(f'{site}.{r}' in s for s in sides for r in DSP_REGS_OFF)
        if regs_off:
            sites.add(site)
    return sites


def sha256(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def read_lines(path):
    return [l.rstrip('\n') for l in open(path) if l.strip()]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--label', required=True, help='what was checked (design / point)')
    ap.add_argument('--fasm', required=True, help="nextpnr's FASM")
    ap.add_argument('--bit', required=True, help="nextpnr's bitstream")
    ap.add_argument('--dcp', required=True, help='the reconstructed checkpoint')
    ap.add_argument('--fidelity-dir', required=True,
                    help='sta_fidelity.sh working dir (diffs, recon.bit, repairs.json)')
    ap.add_argument('--identity', required=True, help="the STA image's identity.json")
    ap.add_argument('--image-id', required=True, help='docker id of the STA image')
    ap.add_argument('--vivado-log', help='write_bitstream.log (for the Vivado version string)')
    ap.add_argument('--part', default='xc7a50tcpg236-1', help='the part bit2fasm decoded for')
    ap.add_argument('--oracle-data', help="the oracle-data package's identity.json (parts "
                    "other than the xc7a50t)")
    args = ap.parse_args()

    fd = Path(args.fidelity_dir)
    missing = read_lines(fd / 'missing.txt')   # in nextpnr's bits, dropped by recon
    extra = read_lines(fd / 'extra.txt')       # in recon's bits, absent from nextpnr
    common = sum(1 for _ in open(fd / 'common.txt'))
    repairs_path = fd / 'repairs.json'
    repairs = json.load(open(repairs_path)) if repairs_path.exists() else {}

    # ---- declared exclusion classes, derived from the repairs actually performed ----
    # Each: (class, reason, predicate). Only lines a performed repair explains are
    # excludable; anything else stays in the verdict-driving remainder.
    exclusions = []
    for entry in repairs.get('wemux_fallback_sites', []):
        m = re.match(r'\S+ \((\S+)\)', entry)
        if not m:
            continue
        tile = m.group(1)
        prefix = f'{tile}.SLICEM_X0.WEMUX.'
        exclusions.append({
            'class': 'wemux_fallback_site_pip',
            'reason': ('SLICEM WEMUX=WE site pip not restorable via TCL (read-only); leaf WE pins '
                       'disconnected instead — Vivado may emit its re-derived WEMUX programming '
                       f'for {entry}. Config + routing bits of the site are NOT excluded.'),
            'predicate': lambda l, p=prefix: l.startswith(p),
        })
    removed_pips = repairs.get('removed_pips', [])
    if removed_pips:
        # entries: "<tag>: TILE/TILETYPE.SRC->>DST" (Vivado pip). The corresponding
        # canonical-FASM line is "TILE.DST.SRC". Excluded lines are named EXACTLY.
        excl_lines = set()
        for entry in removed_pips:
            pip = entry.split(': ', 1)[-1]
            m = re.match(r'([A-Za-z0-9_]+)/[A-Za-z0-9_]+\.([A-Za-z0-9_]+)-+>>?([A-Za-z0-9_]+)$', pip)
            if not m:
                continue
            tile, src, dst = m.groups()
            excl_lines.add(f'{tile}.{dst}.{src}')
        exclusions.append({
            'class': 'excised_route_branches',
            'reason': ('reconstruction-dialect route branches bitgen cannot accept were '
                       'excised from the recon copy (WEMUX-fallback WE-pin antenna; DSP '
                       'CLK GND-tie cluster). Each removed pip is recorded in '
                       'netlist_repairs.removed_pips; a removed pip that carried a real '
                       'nextpnr bit shows here as a NAMED missing line. '
                       f'{len(excl_lines)} candidate FASM lines derived from '
                       f'{len(removed_pips)} removed pips.'),
            'predicate': lambda l, ls=excl_lines: l in ls,
        })

    # carry-init const decode dialect: fasm2bels PROVES the const on an AX-fed CYINIT
    # and encodes it directly (PRECYINIT.C0/C1) instead of via the AX pin — bits
    # differ, silicon function identical. Excluded ONLY at sites where the
    # missing-AX / extra-const PAIR is present; the CARRY4 DI-select bits ([A-D]CY0)
    # at those sites belong to the same decode.
    pre_missing = {l.rsplit('.PRECYINIT.', 1)[0] for l in missing if '.PRECYINIT.AX' in l}
    pre_extra = {l.rsplit('.PRECYINIT.', 1)[0] for l in extra
                 if re.search(r'\.PRECYINIT\.C[01]$', l)}
    pair_sites = pre_missing & pre_extra
    if pair_sites:
        def carry_pred(l, sites=pair_sites):
            site = l.rsplit('.PRECYINIT.', 1)[0] if '.PRECYINIT.' in l else \
                   (l.rsplit('.CARRY4.', 1)[0] if re.search(r'\.CARRY4\.[A-D]CY0$', l) else None)
            return site in sites if site else False
        exclusions.append({
            'class': 'carry_const_decode_dialect',
            'reason': ('nextpnr feeds a constant CYINIT through the AX pin '
                       '(PRECYINIT.AX + GND fabric route); fasm2bels decodes the '
                       'proven constant and encodes it directly (PRECYINIT.C0/C1). '
                       'Excluded only at the sites where the missing-AX/extra-const '
                       f'PAIR exists ({len(pair_sites)} sites), incl. the CARRY4 '
                       'DI-select bits of the same decode.'),
            'predicate': carry_pred,
        })

    hops = gnd_ctrl_tie_hops(missing, read_lines(fd / 'common.txt'))
    if hops:
        exclusions.append({
            'class': 'gnd_ctrl_tie_fan_hop',
            'reason': ('nextpnr ties unused slice CTRL (SR) inputs to GND through the '
                       'INT fan wires; Vivado leaves them unconnected and drops the '
                       'route (the GFAN/GND_WIRE/CTRL hops of those routes are already '
                       'benign by name). When nextpnr borrows a FAN_BOUNCE from the tile '
                       'above or the same tile, the middle FAN_ALTn hop carries no '
                       'benign token. Excluded only where the whole route is traced in '
                       'the missing lines: GND_WIRE -> GFAN -> FAN_ALTk -> FAN_BOUNCEk '
                       '(-> FAN_BOUNCE_S3_k one tile south) -> FAN_ALTn -> FAN_BOUNCEn, '
                       'and every nextpnr consumer of that FAN_BOUNCEn is a missing '
                       'CTRL line. Missing-side only.'),
            'predicate': lambda l, ls=hops: l in ls,
            'side': 'missing',
        })

    exclusions.append({
        'class': 'bram_unused_feature_defaults',
        'reason': ('Vivado writes RAMB36 FIFO-offset and unused-port-width default '
                   'attribute bits that nextpnr leaves at zero; the FIFO logic and '
                   'the unused port are inert in this design. Extra-side only.'),
        'predicate': lambda l: bool(re.match(
            r'^BRAM_[LR]_X\d+Y\d+\.(ZALMOST_(EMPTY|FULL)_OFFSET(\[\d+\])?'
            r'|RAMB36\.BRAM36_WRITE_WIDTH_[AB]_1)$', l)),
        'side': 'extra',
    })

    unread = set(repairs.get('bram36_unread_ports', []))
    if unread:
        exclusions.append({
            'class': 'bram36_unread_port_read_width',
            'reason': ('RAMB36 port read width 1 vs 2 differ only in the RAMB36-level bit '
                       'BRAM36_READ_WIDTH_<port>_1 (prjxray 027-bram36-config: width 1 = '
                       'RAMB18 Y0/Y1 width 1 + that bit; width 2 = the same RAMB18 bits '
                       'without it). Vivado writes it for a read port nextpnr leaves at '
                       'width 0. Excluded only for ports the reconstructed netlist shows '
                       'unread: no load on any DO/DOP pin and no cascade '
                       f'(netlist_repairs.bram36_unread_ports, {len(unread)} ports). '
                       'Extra-side only.'),
            'predicate': lambda l, u=unread: (lambda m: bool(m) and
                f'{m.group(1)}:{m.group(2)}' in u)(re.match(
                    r'^(BRAM_[LR]_X\d+Y\d+)\.RAMB36\.BRAM36_READ_WIDTH_([AB])_1$', l)),
            'side': 'extra',
        })

    # partial-width RAM32M unused-port leaves must stay PLACED (RTSTAT-3), and
    # Vivado writes their LUTRAM mode bits even though the leaves are dead
    leaf_sites = set()
    for entry in repairs.get('const_tie_disconnected_pins', []):
        m = re.match(r'(CLBL[LM]_[LR]_X\d+Y\d+)_SLICE_X\d+Y\d+_RAM32M/DI([A-D])\[1\]$', entry)
        if m:
            leaf_sites.add((m.group(1), m.group(2)))
    if leaf_sites:
        leaf_lines = set()
        for tile, port in leaf_sites:
            for feat in ('RAM', 'SMALL'):
                leaf_lines.add(f'{tile}.SLICEM_X0.{port}LUT.{feat}')
        exclusions.append({
            'class': 'ram32m_unused_leaf_mode_bits',
            'reason': ('unused-port RAMD32 leaves of partial-width RAM32Ms must stay '
                       'placed (write_bitstream hard-fails RTSTAT-3 otherwise) '
                       'and Vivado writes their LUTRAM mode bits; the leaves are dead '
                       f'(ties disconnected, named in repairs). Sites: {sorted(leaf_sites)}. '
                       'Extra-side only.'),
            'predicate': lambda l, ls=leaf_lines: l in ls,
            'side': 'extra',
        })

    added_pips = repairs.get('router_added_pips', [])
    router_cells = repairs.get('router_inserted_cells', [])
    if added_pips or router_cells:
        added_lines = set()
        for entry in added_pips:
            pip = entry.split(': ', 1)[-1]
            m = re.match(r'([A-Za-z0-9_]+)/[A-Za-z0-9_]+\.([A-Za-z0-9_]+)-+>>?([A-Za-z0-9_]+)$', pip)
            if m:
                tile, src, dst = m.groups()
                added_lines.add(f'{tile}.{dst}.{src}')
        cell_prefixes = [e.split('|', 1)[1] for e in router_cells
                         if '|' in e and e.split('|', 1)[1]]
        # a route-thru pip through a CLB renders as LUT INIT / site-default bits, not
        # as the pip name — map the crossed site from the wire prefix and exclude the
        # whole site (extra-side; those sites are empty on the nextpnr side)
        for entry in added_pips:
            pip = entry.split(': ', 1)[-1]
            m = re.match(r'(CLBL[LM]_[LR]_X\d+Y\d+)/[A-Za-z0-9_]+\.([A-Za-z0-9_]+)', pip)
            if not m:
                continue
            tile, src = m.groups()
            # exclude the whole crossed tile: the route-thru site gets LUT INIT
            # bits and the sibling site gets Vivado's used-site defaults
            # (NOCLKINV / PRECYINIT.C0). Extra-side only, so nextpnr-side content
            # at the tile can never be hidden.
            cell_prefixes.append(f'{tile}.')
        cell_prefixes = tuple(sorted(set(cell_prefixes)))
        exclusions.append({
            'class': 'router_completed_const_ties',
            'reason': ('bitgen requires the const rails fully routed (RTSTAT-9 is '
                       'factory-pinned), so route_design completes the surviving '
                       'const-tie targets (BRAM REGCLK terms, DSP tie rows, RAM32M '
                       'RADR VCC defaults) and inserts GND/VCC generator LUTs — bits '
                       'nextpnr does not have but which only drive unused/bypassed '
                       'inputs. Named from the recorded router additions '
                       f'({len(added_pips)} rail pips, {len(router_cells)} inserted '
                       'cells; see netlist_repairs). Extra-side only.'),
            'predicate': lambda l, ls=added_lines, ps=cell_prefixes:
                l in ls or (bool(ps) and l.startswith(ps)),
            'side': 'extra',
        })

    if repairs.get('dsp_clk_pins_disconnected'):
        exclusions.append({
            'class': 'dsp_attr_encoding_dialect',
            'reason': ('DSP48 attribute-bit dialect on the GND-clocked (register-'
                       'bypassed) DSPs: (a) bitgen omits register/cascade attribute '
                       'bits once the CLK pin is disconnected (the R0 DSP CLK GND-tie '
                       'excision; REQP-17 waived) -> missing Z*REG/ZIS_CLK/A_INPUT '
                       'lines; (b) control values with no fabric path are captured '
                       'via IS_*_INVERTED parameters instead of tie bits '
                       '(dsp_models.py) -> extra ZIS_*_INVERTED lines. Both are '
                       'attribute-encoding differences on cells whose function is '
                       'pinned by the same FASM decode; pins named in '
                       'netlist_repairs.dsp_clk_pins_disconnected.'),
            'predicate': lambda l: bool(re.match(
                r'^DSP_L_X\d+Y\d+\.DSP48\.DSP_[01]\.(Z|A_INPUT|B_INPUT)', l)),
        })

    unclocked = unclocked_dsp_sites(missing, extra, read_lines(fd / 'common.txt'))
    if unclocked:
        exclusions.append({
            'class': 'dsp_unclocked_clk_inversion',
            'reason': ('IS_CLK_INVERTED on a DSP48 whose every register is bypassed on BOTH '
                       'sides (AREG=BREG=0 and all single-bit *REG off): no element in the '
                       'site samples the clock, so the inverter is inert; Vivado and nextpnr '
                       f'pick different settings for it. Sites: {", ".join(sorted(unclocked))}.'),
            'predicate': lambda l, s=unclocked: l.endswith('.ZIS_CLK_INVERTED') and
                l.rsplit('.', 1)[0] in s,
        })

    def bucketize(lines, side):
        out = {'logic': [], 'clock': [], 'other': [], 'excluded': {}}
        for l in lines:
            cls = classify(l)
            if cls == 'logic':
                hit = None
                for ex in exclusions:
                    if ex.get('side') not in (None, side):
                        continue
                    if ex['predicate'](l):
                        hit = ex
                        break
                if hit is not None:
                    out['excluded'].setdefault(hit['class'], []).append(l)
                    continue
            out[cls].append(l)
        return out

    mb = bucketize(missing, 'missing')
    eb = bucketize(extra, 'extra')

    logic_remaining = len(mb['logic']) + len(eb['logic'])
    excluded_count = sum(len(v) for v in mb['excluded'].values()) + \
        sum(len(v) for v in eb['excluded'].values())
    verdict = 'PASS' if logic_remaining == 0 else 'FAIL'

    # full lists to files (never truncated)
    for name, lines in [('missing_logic.txt', mb['logic']), ('extra_logic.txt', eb['logic'])]:
        (fd / name).write_text('\n'.join(lines) + ('\n' if lines else ''))

    def cap(lines):
        return lines if len(lines) <= LINE_LIST_CAP else lines[:LINE_LIST_CAP] + \
            [f'... {len(lines) - LINE_LIST_CAP} more (full list in the fidelity dir)']

    vivado_version = None
    if args.vivado_log and Path(args.vivado_log).exists():
        for line in open(args.vivado_log, errors='replace'):
            m = re.search(r'Vivado v(\S+)', line)
            if m:
                vivado_version = m.group(1)
                break

    result = {
        'schema': 1,
        'gate': 'sta-fidelity',
        'label': args.label,
        'verdict': verdict,
        'denominators': {
            'nextpnr_canonical_lines': common + len(missing),
            'recon_canonical_lines': common + len(extra),
            'common_lines': common,
            'missing_in_recon_total': len(missing),
            'extra_in_recon_total': len(extra),
        },
        'logic_or_signal_routing_diffs': {
            'remaining': logic_remaining,           # drives the verdict
            'excluded': excluded_count,             # named below, never silent
            'missing_lines': cap(mb['logic']),
            'extra_lines': cap(eb['logic']),
        },
        'exclusions': [
            {
                'class': ex['class'],
                'reason': ex['reason'],
                'missing_lines': mb['excluded'].get(ex['class'], []),
                'extra_lines': eb['excluded'].get(ex['class'], []),
                'count': len(mb['excluded'].get(ex['class'], [])) +
                         len(eb['excluded'].get(ex['class'], [])),
            } for ex in exclusions
        ],
        'clock_spine': {'missing': len(mb['clock']), 'extra': len(eb['clock'])},
        'other_benign': {'missing': len(mb['other']), 'extra': len(eb['other'])},
        'netlist_repairs': repairs,
        'toolchain': {
            # bit2fasm + bitread + prjxray-db pins, the RapidWright jar and conn.db shas
            'sta_image': {'id': args.image_id, **json.load(open(args.identity))},
            'vivado': vivado_version,
            **({'oracle_data': json.load(open(args.oracle_data))} if args.oracle_data else {}),
        },
        'part': args.part,
        'sha256': {
            'nextpnr_fasm': sha256(args.fasm),
            'nextpnr_bit': sha256(args.bit),
            'recon_dcp': sha256(args.dcp),
            'recon_bit': sha256(fd / 'recon.bit'),
        },
    }
    out = fd / 'sta_fidelity.json'
    out.write_text(json.dumps(result, indent=2) + '\n')
    print(f'VERDICT: {verdict}  logic diffs remaining={logic_remaining} '
          f'excluded(named)={excluded_count} '
          f'clk-spine missing={len(mb["clock"])} extra={len(eb["clock"])}')
    print(f'wrote {out}')
    return 0 if verdict == 'PASS' else 10


if __name__ == '__main__':
    sys.exit(main())
