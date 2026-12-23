# shortshift reference

Everything beyond the [README](../README.md)'s install and quick start: commands, updating,
add-ons, the project file, examples, notes, and the repository layout.

## Commands

The installer adds `ss` as a short name for `shortshift` only when no other `ss` command exists.

| Command | Does |
|---|---|
| `ss install <tc>` · `ss list` · `ss default <tc>` | Manage toolchains (`--build-image` builds locally) |
| `ss build [--toolchain <tc>]` | Build the bitstream |
| `ss flash` | Program the board |
| `ss sim` | Run the project's testbench (`[sim]` in `shortshift.toml`) |
| `ss doctor` | Check Docker, toolchains, Vivado, programmer |
| `ss setup [--yes] [--with …] [--without …]` | Linux: install or change the toolchain, editor and examples (Surfer, an extra app: `--with surfer`); asks first, the installer runs it |
| `ss run -- <cmd>` | Run a tool from the toolchain image in the project |
| `ss vault show · export · collect` | Read the build record; sweep options with timing |
| `ss addon list` · `install` · `uninstall <name>` | Optional add-ons and chip databases (see below) |
| `ss examples [DIR]` | Copy the example designs; each becomes its own git repository with one commit (`git diff` shows your changes, `git restore .` undoes them) |
| `ss update [--check] [--version X]` · `ss uninstall` | Update or roll back; remove shortshift (see below) |

On Arch, `ss setup` uses `paru` or `yay` to install the chosen editor from the Arch User
Repository (AUR): `vscodium-bin` (default yes) or `visual-studio-code-bin` (default no).
It runs `<helper> -S --needed <package>`, then adds the editor's extensions and settings.
The helper handles package review and sudo prompts in the terminal, including when
`install.sh` runs setup. Answer no or pass `--without codium` to skip VSCodium.
Without a helper or terminal, setup prints the install command instead.

## Build and simulation output

`ss build` prints timed steps instead of tool transcripts. Yosys synthesizes the design;
nextpnr places and routes it. The full transcript is in `build/<toolchain>/build.log`,
for example `build/openxc7/build.log`.

`ss sim` prints compile and run steps. The testbench's output stays visible, and compiler
failures show all diagnostics. The transcript is in `build/sim.log`. The final line names
the waveform when the simulator reports a VCD file that exists.

Logs are overwritten on each run. Failed builds show the failed step and the last 25
output lines. Add `-v` or `--verbose` to either command to stream all tool output while
still saving the log. Step lines use the same plain text in a terminal or a pipe.

## Shell completions

`shortshift completions <bash|zsh|fish|powershell>` prints a script. On Linux and macOS,
`shortshift setup` installs the bash and fish ones where those shells load them by
themselves (`~/.local/share/bash-completion/completions/`, which needs the
bash-completion package, and `~/.config/fish/completions/`); it edits no shell profile.
For the others, install once and regenerate after updating shortshift:

- **Bash without bash-completion:** add `source <(shortshift completions bash)` to
  `~/.bashrc` (on macOS, `~/.bash_profile` for login shells).
- **Zsh:** add `autoload -Uz compinit; compinit` and then
  `source <(shortshift completions zsh)` to `~/.zshrc`.
- **Fish:** run `mkdir -p ~/.config/fish/completions`, then
  `shortshift completions fish > ~/.config/fish/completions/shortshift.fish`.
- **PowerShell 5.1 or newer:** run
  `New-Item -ItemType Directory -Force (Split-Path $PROFILE)` if the profile folder
  does not exist. Add `shortshift completions powershell | Out-String | Invoke-Expression`
  to `$PROFILE`. The Windows command forwards generation to its installed WSL launcher;
  the script registers both `shortshift` and the installer's `ss` command.

Open a new shell to load the script. On Linux, `ss` may be the system's socket tool;
these scripts do not replace its completions.

## Updating and uninstalling

`ss update` installs the latest release's launcher, then reinstalls each toolchain, add-on
and chip database whose packaged version changed, and removes the images and downloads nothing
uses any more. `--check` only says what would change; `--version 0.1.0` installs that
release instead (a rollback, toolchains included). `ss doctor` says when installed
toolchains differ from the versions this launcher expects. On Windows run the same commands in
PowerShell: `shortshift.exe` replaces itself and the launcher inside WSL.

`ss uninstall` lists what it will remove and asks first: shortshift's Docker images, the
home (`~/.shortshift`), the PATH lines `install.sh` added, and the launcher. Docker and
the docker group stay. On Windows, `shortshift uninstall` (or Settings > Apps > shortshift)
removes the shortshift WSL system (copy out projects kept inside it first), the exe and its
PATH entry, and asks separately about usbipd-win, VS Code, VSCodium and Surfer when setup
installed them. On Arch, uninstall offers only editors recorded as installed by setup;
if you choose removal, it prints `<helper> -R <package>` for you to run in a terminal.

## Add-ons and chip databases

`ss addon list` shows both kinds, installed or not; `ss addon install <name>` and
`ss addon uninstall <name>` work for either.

| Name | What it is |
|---|---|
| `sta` | Uses Vivado to check timing after an open-source build. Requires Vivado. |
| `openxc7-legacy` | The older nextpnr-xilinx engine, for `ss build --toolchain openxc7 --flow legacy` |
| `chipdb-<die>` (e.g. `chipdb-xc7a50t`, `chipdb-xc7k480t`) | An FPGA's routing database. A build downloads the one it needs on first use; install ahead of time for offline work |
| `chipdb-legacy-<device>` | The same for the legacy engine |

## A project

A project needs only `shortshift.toml` for configuration, alongside its HDL and constraints.
Put it in the root folder and include the `#:schema` line:

```toml
#:schema https://shortshift.doubularity.dev/schema.json
[design]
top     = "my_top"
sources = ["my_top.sv", "core.sv"]
xdc     = "basys3.xdc"            # pin constraints

[sim]                             # optional; for `ss sim`
top     = "tb_my_top"
sources = ["tb_my_top.sv"]        # the design's sources are added

[yosys]
flags = "-nodsp"                  # optional synthesis settings
```

`sources` (in `[design]` and `[sim]`) takes files, globs and folders: `"top.sv"`,
`"rtl/*.sv"`, `"rtl/**/*.v"`, or `"rtl/"` for every `.v` and `.sv` in it (headers come in
through `` `include ``). shortshift puts each SystemVerilog package before the files that use
it; a file of global `` `define``s that others need should be listed first by name.

Setup writes editor settings and `User/tasks.json` for VSCodium and VS Code. These tasks
work in any project folder: `shortshift: build` is the default build task (**Ctrl+Shift+B**),
`shortshift: sim` is the default test task, and `shortshift: flash` programs the board.
Existing settings and tasks with the same labels stay unchanged.
No project-local editor files are needed.

shortshift covers HDL → bitstream → board. A project with firmware or generated source code
may want [Makefiles](https://makefiletutorial.com/) or another build system around it as
well, as [`examples/riscv-otter`](../examples/riscv-otter/Makefile) does for its CPU's firmware.

## Examples

`rca` (a 4-bit adder, the [example](example-rca.md) design), `riscv-otter`
and `riscv-hazard3` (RISC-V CPUs on the Basys3).

## Notes

- **Vivado** is optional and comes from your own install (`vivado` on PATH or
  `VIVADO_BIN`); Linux or WSL only.
- **Flashing on Windows:** setup installs usbipd-win. `shortshift flash`, in the shortshift
  Linux system or in PowerShell, attaches the board to Linux; the first time, Windows asks
  for administrator approval. Where a firewall blocks usbipd-win's connection to WSL (common
  on computers an organisation manages), flash attaches the board through WSL itself
  instead; if that fails too, it names the bitstream to load with Digilent Adept or Vivado
  Hardware Manager.
- **Windows projects** are fastest inside WSL (`\\wsl$\shortshift\home\<you>`).
- **Home:** `~/.shortshift` (`SHORTSHIFT_HOME`). Pointing it at a clone of this repo runs
  from that checkout instead (developers).
- **Chipdbs** (nextpnr's device databases) are per-device packages. Builds fetch a
  published one on first use; a part without one stops and asks you to build it once with
  `shortshift chipdb install <part>` (a compile: minutes for small parts, long and ~15 GB
  of memory for the xc7k480t).
- **Other parts:** set `part` in `[design]`. Open-flow bitstreams get known part fixes
  applied (`shortshift bitfix`). The STA oracle builds a part's data on first use
  (`vault collect`); parts with pinned data: xc7a50t, xc7a100t (csg324-1), xc7k480t
  (ffg1156-2).

## Repository

| Path | |
|---|---|
| `crates/` | The Rust crates: `launcher_cli` (the CLI; see [`ARCHITECTURE.md`](../crates/launcher_cli/ARCHITECTURE.md)), `windows_exe` (`shortshift.exe`: Windows setup and forwarder), `svelab` and `shortshift-contract` |
| `images/` | Shared toolchain base and WSL distribution |
| `modules/` | Toolchain wrappers (`vivado`, `openxc7`) and the [STA add-on](../modules/sta/README.md) |
| `examples/` | Example designs |
| `packaging/` | Installers (`install.sh`, `install.ps1`) and winget manifests |
| `guides/` | These guides; the site renders them |
| `site/` | The site generator (`build.py`) |
| `assets/logo/` | Logo: marks, lockups, icon, favicon (SVG + PNG) |

Related repos: `openxc7_install` (the default open toolchain recipe), `opensstore` (split flows) and the `nextpnr-xilinx` fork.

**Build from source:** `cargo build && cargo test`.

## Preview: split flow and floorplans

> **Beta.** Less tested than the rest of shortshift; behavior and file formats may change.

opensstore can also build a design as separately placed and routed partitions ("gens")
bound into one bitstream, reusing unchanged partitions between builds
(`shortshift build --flow bind`). A split build needs `plan = "split_flow.json"` in
`[design]` (the partitions). Limits: setup-only timing (no hold), one clock per partition,
`clk`/`rst` naming. Split-flow examples and stress designs ship with opensstore.
