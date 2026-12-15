# STA add-on: Vivado timing on nextpnr's placement and routing

Runs Vivado's static timing analysis on the **exact** placement and routing an open flow
produced, clock tree included. nextpnr's own timing is clock-skew-blind, so its fmax is an
estimate; this gives real setup and hold slack on the same implementation.

```
build/opensstore-bind/bind.fasm
  └─ fasm2bels                   → bind.netlist + bind.phys  (FPGA interchange, rebuilt from the FASM)
  └─ RapidWright PhysicalNetlistToDcp → bind_inter.dcp
  └─ your Vivado: open_checkpoint → report_timing → setup/hold slack (JSON)
```

Vivado only opens the routed checkpoint; it does not place or route, so the timing is on
nextpnr's routing.

## Use

```sh
shortshift addon install sta          # the shortshift-sta image (or --build-image)
shortshift vault collect --project .  # builds, records runtime, runs the oracle per build
```

`run_sta.sh <example> [period_ns]` runs it by hand with `STA_IMAGE` set to the image.
Vivado comes from `VIVADO_BIN` or `vivado` on PATH (Linux or WSL).

## What is in the image

`Dockerfile.sta` (`build_sta_image.sh`) builds from pinned sources on shortshift-base:
f4pga-xc-fasm2bels `24d1e31a` with `fasm2bels/nextpnr_fasm.patch` and
`fasm2bels/dsp_models.py`, python-fpga-interchange `04a02101`, f4pga-rr-graph `b8f0ebb6`,
RapidWright 2022.2.1 (release jar, sha256 `7c67d3fa…`), gson 2.8.5 and a Temurin 17 JRE.
The xc7a50t connection database is built into the image; other parts are packages (see
"Other parts"). For sta-fidelity it also carries
prjxray `bit2fasm` and `bitread`, both from prjxray `ae546d6b` (the commit fasm2bels pins),
reading the base's prjxray-db `381966a7`. `/opt/sta/identity.json` records the shas and
commits.

## Other parts

The image carries the xc7a50t's data (the 35T is the same die). Any other 7-series part
needs an oracle-data package: the fasm2bels connection database for the part and
RapidWright's device file for its die. `vault collect` builds it on demand on the installed
image (`Dockerfile.oracle-data`) into `<home>/oracle/<part>/` (`~/.shortshift/oracle/`), one package per
part including the speed grade. Both files must match `oracle_data.sha256`; a part with no
pin fails the build and prints the shas to review and add. Their shas join the reading's
key (`sstore oracle --oracle-data`), so xc7a50t keys are unchanged. By hand:
`STA_ORACLE_DATA=<package dir> run_sta.sh …` (and the same for `sta_fidelity.sh`).

| Part | conn.db | build |
|---|---|---|
| xc7a100tcsg324-1 | 828 MB | ~1.5 min |
| xc7k480tffg1156-2 | 4.1 GB | ~7 min, several GB of memory |

## sta-fidelity: is the timed design nextpnr's design?

The slack is only as good as fasm2bels' reconstruction. sta-fidelity checks it with no
hardware: host Vivado writes a bitstream from the reconstructed checkpoint, prjxray
`bit2fasm --canonical` turns it and nextpnr's own bitstream into FASM with the same tool
and database, and the sorted diff is classified.

```sh
shortshift vault collect --project . --fidelity   # gate every oracle reading of the sweep
STA_IMAGE=… run_sta.sh --fidelity <example>       # by hand: STA, then the gate
STA_IMAGE=… sta_fidelity.sh --fasm F --bit B --dcp D --out DIR   # any checkpoint
```

`sta_fidelity_verdict.py` sorts each differing line into logic/signal routing (SLICE, CLB,
LUT, RAMB, DSP and INT signal pips), clock spine or benign (IO pad defaults, GND ties).
`write_bitstream_from_dcp.tcl` repairs only what bitgen refuses (LUTRAM WEMUX, ties to
pins the route never reaches, DSP CLK ties) and logs every repair to `repairs.json`; the
verdict turns those into named, counted exclusions. **PASS only if no logic or routing diff
is left outside them.** The verdict JSON (`sta_fidelity.json`: verdict, denominators,
counts, every exclusion with its lines, the repairs, the STA image identity, Vivado
version, input shas) goes to `.vault/<design>/builds/<build>/sta_fidelity/<oracle key>.json`
beside the reading it checks. A FAIL fails the collect; never widen an exclusion to make a
design pass.

**RapidWright stays at 2022.2.1.** 2023.2.1 breaks long-wire restore, and 2024 and later
silently drop all routing, so the "timing" is on estimated delays. Every result records the
bridge version.

## Known limits

- fasm2bels predates nextpnr as a producer: `nextpnr_fasm.patch` adapts it to nextpnr's
  minimal FASM (omitted defaults, carry detection, `*_INT_INTERFACE_*` tiles, and an HR
  IOB site that carries only its bank's LVCMOS18 `STEPDOWN`, which nextpnr sets on both
  sites of a pair, e.g. on an XC7K480T's 1.8 V banks).
  `dsp_models.py` adds the DSP48E1 support upstream lacks. It decodes the register
  settings, `A/B_INPUT`, `USE_DPORT` and the inverters of the fabric-routable control pins
  (OPMODE[5:0], ALUMODE[1:0], CARRYIN) from nextpnr's FASM. The hardwired-GND control bits
  (OPMODE[6], ALUMODE[3:2], INMODE) stay not-inverted: a design that needs one of them at 1
  gets a warning in the fasm2bels log and a FAIL naming the bit. `fixtures/dsp_mac` and
  `fixtures/dsp_comb` exercise both register modes.
- Every result shows one "net with routing errors": the unused second BUFG input. Harmless.
- The clock is defined at the BUFG output; the pad-to-BUFG leg is not timed.
- `LUTLP-1` loops reported on fractured LUTs are false positives.
- sta-fidelity needs nextpnr's bitstream beside the FASM (`<stem>.bit`). `vault collect --fidelity` covers
  opensstore points only (openxc7 not yet).

