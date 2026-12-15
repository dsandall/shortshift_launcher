# riscv-hazard3 — Hazard3 RV32I CPU in the Otter board harness

This variant of `examples/riscv-otter` compares Otter's multicycle CPU with the
pipelined Hazard3 CPU across the toolchains (opensstore, openXC7, Vivado).
Both use the same board, firmware and mega-tester check.

Everything *outside* the CPU+memory subsystem is identical to `riscv-otter`:
the board wrapper, the MMIO map, the seven-seg/LED peripherals, the serial
`programmer`, the UART-TX test-reporting path, the firmware, and `test.py`. The
comparison is between the processor cores and their memory subsystems.

## What's inside

| Layer | riscv-otter | riscv-hazard3 (this example) |
|-------|-------------|------------------------------|
| Board wrapper | `OTTER_Wrapper_Programmable` | `HAZARD3_Wrapper_Programmable` (same ports/MMIO/peripherals) |
| CPU subsystem | `OTTER_MCU` (multicycle CPU + custom byte memory) | `HAZARD3_MCU` (Hazard3 core on AHB-Lite + AHB SRAM + IOBUS bridge) |
| Core | Otter (rv32i, multicycle) | Hazard3 (rv32i, 3-stage pipeline) |
| Firmware | `firmware/test_main.S` (30 ISA tests) | identical |
| Test | `test.py` (UART P/F/DONE protocol) | identical protocol |

`HAZARD3_MCU.sv` instantiates `hazard3_cpu_1port` (one AHB5 master) and fans it
out to:
- a word-wide **BRAM** at `0x0000_0000` (byte write enables, initialised from
  `firmware/test_main.mem` via `$readmemh`, same scheme as the Otter), and
- an **IOBUS bridge** for the `0x1xxx_xxxx` MMIO window that converts AHB
  data-phase reads/writes into the Otter IOBUS contract the wrapper expects.

The reused Otter `programmer` writes firmware into the BRAM back-door while
holding the CPU in reset.

### Does it need DSP / BRAM (like the Otter)?

- **BRAM: yes** — the 64 KiB main memory (`MEM_WORDS_LOG2 = 14`, ~16× BRAM36),
  the same footprint the Otter uses. (The Hazard3 register file may map to
  LUTRAM/FFs depending on yosys.)
- **DSP: no** — Hazard3 is configured as plain **RV32I** (`EXTENSION_A/C/M = 0`),
  so there is no multiplier to infer. `shortshift.toml` sets `-nodsp`, as in the Otter example.

To later make a DSP/`M`-extension comparison, set `EXTENSION_M = 1` in
`HAZARD3_MCU.sv` and rebuild the firmware with `-march=rv32im`.

## Vendored core

`hazard3_*.v` / `hazard3_*.vh` are [Hazard3](https://github.com/Wren6991/Hazard3)
by Luke Wren (Apache-2.0, see `HAZARD3_LICENSE`), commit
`8af99293` (the `hdl/` tree, flattened into this directory so the cores' bare
`` `include "*.vh" `` directives resolve in the build cwd — yosys is invoked with
no `-I`). The unused `hazard3_cpu_2port.v` and the `debug/` DTM/DM tree are
omitted (`DEBUG_SUPPORT = 0`).

The BRAM read-to-write byte-forwarding in `HAZARD3_MCU.sv` follows the approach
in libfpga's `sram_sync_1r1w` (`R2W_FORWARDING`, same author, WTFPL).

## Build & test

```sh
make sim                # Verilator: the firmware's 30 ISA tests (shortshift sim)
make build              # bitstream (shortshift build; other toolchains: shortshift build --toolchain openxc7)
make flash              # newest bitstream -> Basys3
```

make rebuilds the firmware (`firmware/test_main.mem`, RV32I) when its source changes,
inside the toolchain image (`shortshift run -- make -C firmware`).

## Validation status

- **Verilator functional simulation** (`sim/tb_hazard3.sv`): runs the actual firmware
  through the real Hazard3 + AHB bus + BRAM + IOBUS bridge and reconstructs the
  UART byte stream — **30/30 ISA tests PASS, DONE emitted**. Build & run:
  ```sh
  verilator --binary --timing -sv -Wno-fatal --top-module tb_hazard3 \
      -Mdir sim/obj_dir sim/tb_hazard3.sv *.sv *.v -o Vtb && ./sim/obj_dir/Vtb
  ```
  (This simulation caught a store→load read-after-write hazard in the AHB SRAM that
  the design now fixes. A load whose address phase coincides with the previous
  store's data phase needs read-to-write forwarding, or SW/LW, SB/LB, SH/LH all
  return stale data.)
- **Hardware-in-the-loop: not yet run** on the Basys3.
