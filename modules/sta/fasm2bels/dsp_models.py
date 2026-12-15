""" DSP48E1 fasm2bels model (added for nextpnr/opensstore split-flow STA).

fasm2bels upstream has NO DSP support; this implements a DSP_L/DSP_R tile handler so
CPU-class designs (e.g. the Otter SoC, which uses DSP48E1 for the RISC-V multiplier) can
be reconstructed into the FPGA-interchange physical netlist -> RapidWright DCP -> Vivado
STA flow. Modeled on bram_models.process_bram_site (Site/Bel/add_sink/add_source API).

prjxray DSP feature encoding used here:
  - AREG/BREG: 3-valued. `AREG_0`->0, `AREG_2`->2, else 1 (Vivado default).
  - single-bit pipeline regs (ADREG, ALUMODEREG, CARRYINREG, CARRYINSELREG, CREG, DREG,
    INMODEREG, MREG, OPMODEREG, PREG): prjxray stores the (default-1) value inverted, so
    feature `Z<REG>[0]` present => register = 0, absent => 1.
  - A_INPUT/B_INPUT[0] present => 'CASCADE', else 'DIRECT'. USE_DPORT[0] => TRUE.
  - ZIS_CLK_INVERTED present => IS_CLK_INVERTED=0 (not inverted). ZIS_OPMODE_INVERTED[n]
    present => that OPMODE inversion bit = 0.
  - MASK[45:0]/PATTERN[47:0] taken from the FASM value features.

This is a first cut; correctness is gated by the HIL round-trip (otter-soc -> DCP ->
Vivado write_bitstream -> Basys3 mega-tester, whose 30 ISA tests exercise MUL).
"""
import fasm

from .verilog_modeling import Bel, Site


def get_dsp_site(db, grid, tile, site_name):
    """Return the prjxray Site object for DSP_0 / DSP_1 in a DSP tile."""
    gridinfo = grid.gridinfo_at_tilename(tile)
    tile_type = db.get_tile_type(gridinfo.tile_type)
    sites = sorted(
        tile_type.get_instance_sites(gridinfo), key=lambda s: s.name)
    dsp48s = [s for s in sites if s.type == 'DSP48E1']
    # DSP_0 is the lower site, DSP_1 the upper (sorted by name == by Y).
    idx = 0 if site_name == 'DSP_0' else 1
    return dsp48s[idx]


# DSP48E1 bus ports -> width. Site/bel/cell pin names coincide for a DSP48E1 site.
# Cascade INPUT pins (ACIN/BCIN/PCIN) are NOT declared unconditionally: a sink on an
# uncascaded DSP makes make_routes walk the dedicated ACOUT->ACIN wire down into the
# (unconfigured) DSP below and assert. They are added only when the cascade is active.
# Only fabric-routable control bits are declared as sinks. Per prjxray DSP "always" ppips,
# OPMODE[0:5], ALUMODE[0:1], CARRYINSEL[0:1] route from the IMUX; OPMODE[6], ALUMODE[2:3],
# CARRYINSEL[2] and all of INMODE have no fabric path (hardwired GND at the site, value set
# by IS_*_INVERTED). Declaring those as sinks => NODRIVER; leave them unconnected (Vivado
# defaults DSP control inputs to GND) and capture their value via the IS_*_INVERTED params.
_IN_BUSES = {
    'A': 30, 'ALUMODE': 2, 'B': 18, 'C': 48,
    'CARRYINSEL': 2, 'D': 25, 'OPMODE': 6,
}
_CASCADE_IN_BUSES = {'ACIN': 30, 'BCIN': 18}  # gated on A_INPUT/B_INPUT == CASCADE
_OUT_BUSES = {
    'ACOUT': 30, 'BCOUT': 18, 'CARRYOUT': 4, 'P': 48, 'PCOUT': 48,
}
_IN_SINGLE = [
    'CARRYIN', 'CEA1', 'CEA2', 'CEAD', 'CEALUMODE', 'CEB1',
    'CEB2', 'CEC', 'CECARRYIN', 'CECTRL', 'CED', 'CEINMODE', 'CEM', 'CEP',
    'CLK', 'RSTA', 'RSTALLCARRYIN', 'RSTALUMODE', 'RSTB', 'RSTC',
    'RSTCTRL', 'RSTD', 'RSTINMODE', 'RSTM', 'RSTP',
]
_OUT_SINGLE = [
    'CARRYCASCOUT', 'MULTSIGNOUT', 'OVERFLOW', 'PATTERNBDETECT',
    'PATTERNDETECT', 'UNDERFLOW',
]


def _reg3(set_features, name):
    """AREG/BREG-style 3-valued: <name>_0 -> 0, <name>_2 -> 2, else 1."""
    if name + '_0' in set_features:
        return 0
    if name + '_2' in set_features:
        return 2
    return 1


def _reg1(set_features, name):
    """single-bit register stored inverted: Z<name>[0] present -> 0, else 1."""
    return 0 if 'Z' + name + '[0]' in set_features else 1


def _feature_keys(features):
    """Set bits of the site's FASM lines as '<name>[<bit>]' keys, plus the bare '<name>'
    for unaddressed features. fasm2bels hands the RAW FasmLine set_features over: nextpnr
    writes `ZOPMODEREG[0]` (start=0) and `ZIS_OPMODE_INVERTED[6:0] = 7'b1100101` (one
    multi-bit value), so the address and the bits live in start/value, not in the name.
    Reading only the name (the first cut) never matched a `[n]` key: every control *REG
    decoded as 1, every OPMODE[5:0] inverter as set, and A/B_INPUT, USE_DPORT and the
    ALUMODE/CARRYIN inverters were never read."""
    keys = set()
    for f in features:
        name = f.feature.split('.', 3)[-1]
        for c in fasm.canonical_features(f):
            if c.value == 0:
                continue
            # canonical form drops a [0] address: keep both spellings of bit 0
            bit = c.start or 0
            keys.add('{}[{}]'.format(name, bit))
            if bit == 0:
                keys.add(name)
    return keys


def _inverted(set_features, name, bit=None):
    """IS_<name>_INVERTED bit: prjxray stores it inverted (Z feature set => NOT inverted)."""
    key = 'ZIS_{}_INVERTED'.format(name) + ('' if bit is None else '[{}]'.format(bit))
    return 0 if key in set_features else 1


def _get_value(features, suffix):
    """Pull an '= <int>'-valued feature (e.g. MASK[45:0]) by suffix."""
    for f in features:
        parts = f.feature.split('.')
        if parts[-1].split('[')[0] == suffix and f.value:
            return f.value
    return None


def process_dsp_site(top, tile, site_name, features):
    # feature like DSP_L_X34Y5.DSP48.DSP_0.AREG_0 -> key 'AREG_0'; ZOPMODEREG[0] ->
    # 'ZOPMODEREG[0]'; ZIS_OPMODE_INVERTED[6:0] = 7'b.. -> one key per set bit
    set_features = _feature_keys(features)

    dsp_site = get_dsp_site(top.db, top.grid, tile, site_name)
    site = Site(features, dsp_site)

    bel = Bel('DSP48E1')
    bel.set_bel('DSP48E1')
    site.add_bel(bel, name='DSP48E1')

    # --- parameters ---
    areg = _reg3(set_features, 'AREG')
    breg = _reg3(set_features, 'BREG')
    bel.parameters['AREG'] = areg
    bel.parameters['BREG'] = breg
    bel.parameters['ACASCREG'] = min(areg, 1)
    bel.parameters['BCASCREG'] = min(breg, 1)
    for reg in ('ADREG', 'ALUMODEREG', 'CARRYINREG', 'CARRYINSELREG', 'CREG',
                'DREG', 'INMODEREG', 'MREG', 'OPMODEREG', 'PREG'):
        bel.parameters[reg] = _reg1(set_features, reg)
    bel.parameters['A_INPUT'] = \
        '"CASCADE"' if 'A_INPUT[0]' in set_features else '"DIRECT"'
    bel.parameters['B_INPUT'] = \
        '"CASCADE"' if 'B_INPUT[0]' in set_features else '"DIRECT"'
    bel.parameters['USE_DPORT'] = \
        '"TRUE"' if 'USE_DPORT[0]' in set_features else '"FALSE"'
    if 'USE_SIMD_FOUR12' in set_features:
        bel.parameters['USE_SIMD'] = '"FOUR12"'
    elif 'USE_SIMD_FOUR12_TWO24' in set_features:
        bel.parameters['USE_SIMD'] = '"TWO24"'
    else:
        bel.parameters['USE_SIMD'] = '"ONE48"'
    bel.parameters['USE_MULT'] = '"MULTIPLY"'
    # IS_*_INVERTED: prjxray stores ZIS_<x>_INVERTED present => NOT inverted (bit 0),
    # absent => inverted (bit 1) (cf. ZIS_CLK_INVERTED present on the otter's posedge clk).
    bel.parameters['IS_CLK_INVERTED'] = \
        "1'b0" if 'ZIS_CLK_INVERTED' in set_features else "1'b1"
    # OPMODE[5:0] are fabric-routable (declared sinks); their inverters are set from the
    # ZIS_OPMODE_INVERTED bits (prjxray stores inverted: feature absent => inverted=1).
    # OPMODE[6] is hardwired GND with no fabric path (left unconnected above), so Vivado
    # ties it to a constant through the *straight* OPMODE6INV arc. If we ALSO marked bit 6
    # inverted (the "absent => inverted" default), the param adds the OPMODE6_B arc on top
    # of that GND-tie straight arc => two arcs on OPMODE6INV => PDRC-158 routing-mux
    # contention (write_bitstream fails). So decode only the 6 fabric bits and leave bit 6
    # not-inverted, matching the constant tie. (The otter multiplier uses OPMODE[6]=0; this
    # is gated by the FASM-equivalence diff + the HIL ISA tests that exercise MUL.)
    opinv = 0
    for i in range(6):
        opinv |= _inverted(set_features, 'OPMODE', i) << i
    bel.parameters['IS_OPMODE_INVERTED'] = "7'b{:07b}".format(opinv)
    # ALUMODE[1:0] and CARRYIN are fabric-routable (declared sinks) like OPMODE[5:0];
    # ALUMODE[3:2] and INMODE are hardwired GND, left not-inverted for the same PDRC-158
    # reason as OPMODE[6]. A hardwired bit the FASM inverts (a constant 1 there) cannot be
    # modelled that way: it is reported, and the sta-fidelity diff names its bit.
    aluinv = 0
    for i in range(2):
        aluinv |= _inverted(set_features, 'ALUMODE', i) << i
    bel.parameters['IS_ALUMODE_INVERTED'] = "4'b{:04b}".format(aluinv)
    bel.parameters['IS_CARRYIN_INVERTED'] = "1'b{}".format(
        _inverted(set_features, 'CARRYIN'))
    hard = [('OPMODE', 6)] + [('ALUMODE', i) for i in (2, 3)] + \
        [('INMODE', i) for i in range(5)]
    for name, i in hard:
        if _inverted(set_features, name, i):
            print('WARNING: dsp_models: {} {} {}[{}] is inverted in the FASM (a hardwired '
                  'constant 1); modelled as 0'.format(tile, site_name, name, i))
    mask = _get_value(features, 'MASK')
    if mask is not None:
        bel.parameters['MASK'] = "48'h{:012X}".format(mask)
    pattern = _get_value(features, 'PATTERN')
    if pattern is not None:
        bel.parameters['PATTERN'] = "48'h{:012X}".format(pattern)

    # --- pins (all DSP48E1 pins; unused get pruned later) ---
    in_buses = dict(_IN_BUSES)
    if bel.parameters['A_INPUT'] == '"CASCADE"':
        in_buses['ACIN'] = _CASCADE_IN_BUSES['ACIN']
    if bel.parameters['B_INPUT'] == '"CASCADE"':
        in_buses['BCIN'] = _CASCADE_IN_BUSES['BCIN']
    for port, width in in_buses.items():
        for i in range(width):
            site.add_sink(bel, '{}[{}]'.format(port, i), '{}{}'.format(port, i),
                          bel.bel, '{}{}'.format(port, i))
    for pin in _IN_SINGLE:
        site.add_sink(bel, pin, pin, bel.bel, pin)
    for port, width in _OUT_BUSES.items():
        for i in range(width):
            site.add_source(bel, '{}[{}]'.format(port, i),
                            '{}{}'.format(port, i), bel.bel,
                            '{}{}'.format(port, i))
    for pin in _OUT_SINGLE:
        site.add_source(bel, pin, pin, bel.bel, pin)

    return site


def process_dsp(conn, top, tile, features):
    # group features by DSP_0 / DSP_1
    by_site = {}
    for f in features:
        parts = f.feature.split('.')
        if len(parts) >= 3 and parts[1] == 'DSP48' and parts[2].startswith('DSP_'):
            by_site.setdefault(parts[2], []).append(f)
    for site_name, site_features in by_site.items():
        if any(f.value != 0 for f in site_features):
            top.add_site(process_dsp_site(top, tile, site_name, site_features))
