# Third-party code

shortshift's own code is MIT (`LICENSE`). The example designs include code by others,
listed below with what each file's header states. **Granted** means the author gave the
maintainer permission to redistribute the file here. Granted and credited files are not
covered by this repo's MIT license.

| Files | Author (from header) | Terms | Status |
|---|---|---|---|
| `examples/riscv-hazard3/hazard3_*.v`, `*.vh` | Luke Wren, 2021–2025 | Apache-2.0 (`examples/riscv-hazard3/HAZARD3_LICENSE`) | OK |
| `examples/riscv-otter/`: `OTTER_CPU.sv`, `OTTER_Wrapper.sv`, `ArithLogicUnit.sv`, `CSR.sv`, `ControlUnit.sv`, `CU_Decoder.sv`, `Mult4to1.sv`, `ProgCount.sv`, `registerFile.sv`, `bram_dualport.sv` | J. Callenes (Cal Poly); changes by Keefe Johnson (2020) and P. Hummel | author permission | Granted |
| `programmer.sv`, `uart_rx_word.sv`, `uart_tx_word.sv` (in `riscv-otter`, `riscv-hazard3`) | Keefe Johnson | author permission | Granted |
| `CathodeDriver.sv`, `debounce_one_shot.sv` (in `riscv-otter`, `riscv-hazard3`) | Paul Hummel | author permission | Granted |
| `uart_rx.sv`, `uart_tx.sv` (in `riscv-otter`, `riscv-hazard3`) | nandland.com (<https://nandland.com/uart-serial-port-module/>), changes by Keefe Johnson | nandland: free to use in any design with credit to www.nandland.com; changes: author permission | Credited (file header) |
| `BCD.sv`, `SevSegDisp.sv` (in `riscv-otter`, `riscv-hazard3`) | shortshift rewrite | MIT | OK (header names the replaced original) |

## Toolchain images and the Windows Linux system

shortshift downloads prebuilt container images (from GitHub Releases) and, on Windows,
a WSL root filesystem. They are built from public sources by the Dockerfiles in this repo
(`images/`, `modules/openxc7/`) and opensstore's own repo; each component keeps its license.

| Component | Where | License | Source |
|---|---|---|---|
| Debian 13 (trixie) packages, including make, Python, iverilog, Verilator, g++, the RISC-V gcc and binutils, openFPGALoader, Docker Engine (WSL system) | all images | each package's own (GPL, LGPL, MIT, Apache-2.0 and others); the license of each is in `/usr/share/doc/<package>/copyright` inside the image | <https://snapshot.debian.org> (by package and version, `dpkg -l` in the image) |
| Yosys | toolchain images | ISC | <https://github.com/YosysHQ/yosys> |
| nextpnr (himbaechel, xilinx uarch) and nextpnr-xilinx (openXC7) | toolchain images | ISC | <https://github.com/YosysHQ/nextpnr>, <https://github.com/openXC7> |
| Project X-Ray tools | base image | ISC | <https://github.com/f4pga/prjxray> |
| Project X-Ray database (`prjxray-db`) | toolchain images | CC0-1.0 | <https://github.com/openXC7/prjxray-db> |
| FASM | base image | Apache-2.0 | <https://github.com/chipsalliance/fasm> |
| slang-server v0.3.1 (editor prototype) | base image | MIT (`images/base/slang-server.LICENSE`, installed under `/usr/share/doc/slang-server`) | <https://github.com/hudson-trading/slang-server/tree/v0.3.1> |
| Surfer logo (`crates/windows_exe/assets/surfer-logo.png`, shown beside the Surfer option) | Windows installer | EUPL-1.2 | <https://gitlab.com/surfer-project/surfer> (`surfer/assets/logo-small.svg`) |
| opensstore | opensstore image | MIT; its nextpnr and Yosys patches ISC | opensstore repo (README, License) |

The commits each image builds from are pinned in its Dockerfile, and the shipped files are
pinned by SHA-256 in `modules/images.toml`.

## Provenance

shortshift started in 2026 from the author's thesis work on open FPGA flows. History before
the public release is not included.
