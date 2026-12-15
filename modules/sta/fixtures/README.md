# sta-fidelity fixtures

Small Basys3 (xc7a50t) designs that drive one part of the reconstruction through the gate.
Run one by hand from its folder:

```sh
shortshift build --toolchain opensstore --flow mono --project .
STA_IMAGE=<shortshift-sta image> STA_DIR=opensstore STA_FASM=<top>.fasm STA_TOP=<top> \
  STA_PREFIX=mono ../../run_sta.sh --fidelity <folder> 10.0
```

| Fixture | Covers | Expected |
|---|---|---|
| `dsp_mac` | two clocked DSP48E1 MACs: A/B/M/P registers on, control registers off, OPMODE/ALUMODE/CARRYIN tied through the fabric | PASS, no exclusions |
| `dsp_comb` | one DSP48E1 with every register bypassed (CLK unused) | PASS, one `dsp_unclocked_clk_inversion` line |

Both FAILed before the `dsp_models.py` feature-key fix (control `*REG` decoded as 1,
OPMODE[5:0] inverters all set, ALUMODE/CARRYIN inverters never read); `dsp_comb`'s setup
slack moved from 8.151 to 1.453 ns with the fix.
