//! `shortshift` — the toolchain manager entry point.

use clap::{Parser, Subcommand};
use shortshift::ShortshiftHome;
use shortshift::cli_options::{Openxc7CollectOptions, assignments};
use shortshift::opensstore_driver;
use shortshift::store_cache::CacheMode;
use shortshift::toolchain_stubs::{Toolchains, opensstore, openxc7, vivado};
use std::path::PathBuf;
use std::process::Command;

/// The top-level help, grouped for a student's first read. clap cannot group subcommands,
/// so the list is written here; a test keeps it in step with `Cmd`.
/// Colour (ANSI) follows shortshift's own output: bold headings, commands green, examples
/// cyan. clap strips it when stdout is not a terminal or NO_COLOR is set.
const HELP: &str = "\
{about}

{usage-heading} {usage}

\x1b[1mStart here:\x1b[0m
  \x1b[36mshortshift setup\x1b[0m
  \x1b[36mshortshift examples ~/ss-examples && cd ~/ss-examples/rca && shortshift sim\x1b[0m

\x1b[1mYour design:\x1b[0m
  \x1b[32msim\x1b[0m        Run the project's testbench
  \x1b[32mbuild\x1b[0m      Synthesize, place and route, and write the bitstream
  \x1b[32mflash\x1b[0m      Load the bitstream onto the board over USB
  \x1b[32mview\x1b[0m       Draw the design as SVG (schematic, blocks, fsm, deps)
  \x1b[32mexamples\x1b[0m   Copy the example projects into a folder
  \x1b[32mdoctor\x1b[0m     Check this machine and print a fix for each problem
  \x1b[32msetup\x1b[0m      Check the setup and offer to install missing tools

\x1b[1mToolchains:\x1b[0m
  \x1b[32minstall\x1b[0m    Install a toolchain (opensstore, openxc7, vivado)
  \x1b[32mlist\x1b[0m       List installed toolchains
  \x1b[32mdefault\x1b[0m    Show or set the default toolchain
  \x1b[32mchipdb\x1b[0m     Fetch chip databases for more FPGA parts
  \x1b[32maddon\x1b[0m      Install optional add-ons
  \x1b[32mrun\x1b[0m        Run a command inside a toolchain image

\x1b[1mThis install:\x1b[0m
  \x1b[32mupdate\x1b[0m     Update shortshift and its toolchains (or roll back)
  \x1b[32muninstall\x1b[0m  Remove shortshift from this machine
  \x1b[32mcompletions\x1b[0m  Print shell tab-completion scripts

For tool builders: vault, options-schema

`shortshift help <command>` for details.
";

/// clap's own headings and literals (usage, `shortshift help build`) in the same palette.
const STYLES: clap::builder::styling::Styles = clap::builder::styling::Styles::styled()
    .header(clap::builder::styling::AnsiColor::White.on_default().bold())
    .usage(clap::builder::styling::AnsiColor::White.on_default().bold())
    .literal(clap::builder::styling::AnsiColor::Green.on_default())
    .placeholder(clap::builder::styling::AnsiColor::Cyan.on_default());

#[derive(Parser)]
#[command(
    name = "shortshift",
    about = "shortshift: simulate, build and flash FPGA designs",
    version,
    help_template = HELP,
    styles = STYLES
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum CompletionShell {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

fn completions(shell: CompletionShell, out: &mut dyn std::io::Write) {
    use clap::CommandFactory;
    let shell = match shell {
        CompletionShell::Bash => clap_complete::Shell::Bash,
        CompletionShell::Zsh => clap_complete::Shell::Zsh,
        CompletionShell::Fish => clap_complete::Shell::Fish,
        CompletionShell::Powershell => clap_complete::Shell::PowerShell,
    };
    clap_complete::generate(shell, &mut Cli::command(), "shortshift", out);
    // clap's fish script leaves out positional arguments' choices (`view <blocks|fsm|…>`,
    // `completions <bash|…>`): add them from the same command tree
    if shell == clap_complete::Shell::Fish {
        for sub in Cli::command().get_subcommands() {
            for arg in sub.get_positionals() {
                let values: Vec<String> = arg.get_possible_values().iter().map(|v| v.get_name().to_string()).collect();
                if !values.is_empty() {
                    let _ = writeln!(out, "complete -c shortshift -n \"__fish_shortshift_using_subcommand {}\" -f -a \"{}\"", sub.get_name(), values.join(" "));
                }
            }
        }
    }
    // Windows installs ss.exe too. Do not claim Linux's unrelated `ss` command.
    if shell == clap_complete::Shell::PowerShell {
        clap_complete::generate(shell, &mut Cli::command(), "ss", out);
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Print shell tab-completion scripts
    Completions {
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    /// List installed toolchains (marking the default).
    List,
    /// Print the build option surface as JSON
    ///
    /// The machine-readable option surface (knobs, styles, presets): GUIs and CLIs render
    /// from this instead of mirroring the contract table.
    OptionsSchema,
    /// Show or set the default toolchain
    ///
    /// Prints the default toolchain, or sets it when NAME is given.
    Default {
        #[arg(value_enum)]
        name: Option<Toolchains>,
    },
    /// Install a toolchain (opensstore, openxc7, vivado)
    ///
    /// Downloads the toolchain's prebuilt image (or builds it with --build-image) and the
    /// chip database for the default part, into the shortshift home (~/.shortshift, or
    /// $SHORTSHIFT_HOME).
    Install {
        /// Which toolchain to install.
        #[arg(value_enum)]
        toolchain: Toolchains,
        /// Branch/tag/ref to check the home out at (escape hatch — defaults to trunk).
        /// Only applies while bootstrapping; an existing checkout is left alone.
        #[arg(long)]
        branch: Option<String>,
        /// Compile the toolchain image locally instead of downloading it.
        #[arg(long)]
        build_image: bool,
        /// opensstore only: build from a developer checkout at modules/opensstore
        /// (host nextpnr + sstore) instead of installing the image.
        #[arg(long)]
        source: bool,
        /// opensstore only: the nextpnr engine, himbaechel (openXC7/nextpnr; default) or
        /// legacy (the opensstore fork of nextpnr-xilinx).
        #[arg(long)]
        engine: Option<String>,
    },
    /// Synthesize, place and route, and write the bitstream
    ///
    /// Builds the design in the current folder, or the folder given by `--project`.
    /// Reads `[design]` in `shortshift.toml` and runs its `prepare` command if present.
    /// Does not use the project's `Makefile`.
    Build {
        /// Show all tool output as well as writing the log.
        #[arg(short, long)]
        verbose: bool,
        #[arg(long, value_enum)]
        toolchain: Option<Toolchains>,
        /// Project folder to build in (default: current folder).
        #[arg(long)]
        project: Option<PathBuf>,
        /// Flow within the toolchain (opensstore: bind [default]; mono is an explicit
        /// comparison/debug flow; gens and mono-fp are advanced split-flow points).
        #[arg(long)]
        flow: Option<String>,
        /// mono-fp placement scope: constrain gen cells to the region union, or each gen
        /// to its own region (glue rides the confine_rest knob via
        /// SPLIT_BIND_CONFINE_REST). Mandatory for --flow mono-fp, unplanned elsewhere.
        #[arg(long)]
        fp_scope: Option<String>,
        /// Gen-region floorplan for the gens/bind flow: a normal path (relative to the
        /// invocation cwd, or absolute) to a floorplan JSON. Overrides the plan's
        /// floorplan_json default. The vault keys it by its normalized CONTENT (the
        /// engine-computed content key), never by this path. opensstore gens/bind only.
        #[arg(long)]
        floorplan: Option<String>,
        /// Design parameter override, k=v (declared in [params]; consumed by prepare).
        #[arg(long = "param")]
        params: Vec<String>,
        /// Extra VAR=value passed to make verbatim (e.g. FLOORPLAN_JSON=...).
        #[arg(long = "make-arg")]
        make_args: Vec<String>,
        /// What .sstore may serve this build: full (default) | glue (keep the gen store,
        /// re-derive frontend + glue) | none (cold; oracle readings survive). Cleared
        /// BEFORE the build and stamped on the runtime record — never part of the build id.
        #[arg(long, value_enum, default_value = "full")]
        cache: CacheMode,
    },
    /// Collect and view build data across the option range
    ///
    /// The verification vault: build data across the exposed option range, and its views.
    Vault {
        #[command(subcommand)]
        cmd: VaultCmd,
    },
    /// Copy the example projects into a folder
    ///
    /// Copies them into DEST (default ./shortshift-examples).
    Examples {
        dest: Option<PathBuf>,
    },
    /// Check this machine and print a fix for each problem
    ///
    /// Checks what building, simulating and flashing need. Exits non-zero when the machine
    /// cannot build yet.
    Doctor,
    /// Check the setup and offer to install missing tools
    ///
    /// Linux and macOS (Windows: shortshift.exe). Asks every question first, then installs:
    /// the opensstore toolchain, the VSCodium editor (VS Code instead, if you prefer) with
    /// the slang, Vaporview (waveforms) and TOML extensions, and the examples in
    /// ~/ss-examples; then prints doctor's report. Surfer, a standalone waveform viewer
    /// app, is an extra: only with `--with surfer`.
    /// The defaults match the Windows installer's. With no terminal to ask on, it takes
    /// the defaults. Docker is reported, not installed (on Linux, install.sh sets it up).
    /// Every command that needs sudo is printed first. install.sh runs it at the end.
    Setup {
        /// Take each item's default without asking (VS Code's is no).
        #[arg(long, short)]
        yes: bool,
        /// Do these without asking: toolchain, code, surfer, examples (comma-separated).
        #[arg(long, value_enum, value_delimiter = ',')]
        with: Vec<shortshift::setup::Item>,
        /// Skip these without asking.
        #[arg(long, value_enum, value_delimiter = ',')]
        without: Vec<shortshift::setup::Item>,
        /// Only ask, then print the answers as --with/--without (install.sh's first call).
        #[arg(long, hide = true)]
        decide: bool,
    },
    /// Run the project's testbench
    ///
    /// Compiles and runs the testbench named in shortshift.toml [sim], inside the installed
    /// toolchain image. The waveform lands in build/.
    Sim {
        /// Show all tool output as well as writing the log.
        #[arg(short, long)]
        verbose: bool,
        /// Project folder (default: current folder).
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Run a command inside a toolchain image
    ///
    /// Runs it in the project folder, e.g. `shortshift run -- iverilog -g2012 tb.v top.v`.
    Run {
        /// Project folder (default: current folder).
        #[arg(long)]
        project: Option<PathBuf>,
        /// The command and its arguments.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        cmd: Vec<String>,
    },
    /// Draw the design as SVG (schematic, blocks, fsm, deps)
    ///
    /// Views land in build/views/: schematic, synth, blocks, fsm or deps.
    /// Yosys (the same as `build` uses) and Graphviz run in the toolchain image.
    /// schematic: the design as gates; synth: as FPGA cells after synthesis; blocks: the
    /// top module with its submodules as boxes; fsm: state machines Yosys can extract;
    /// deps: which module instantiates which.
    View {
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(shortshift::views::VIEWS))]
        view: String,
        /// Draw this module (and what it instantiates) instead of the project's top.
        #[arg(long)]
        module: Option<String>,
        /// Project directory (default: current folder).
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Editor language server transport (stdout is reserved for LSP).
    #[command(hide = true)]
    Lsp {
        #[arg(value_parser = ["slang"])]
        server: String,
    },
    /// The Linux end of shortshift.exe's USB tunnel (root, in the shortshift WSL system;
    /// stdin and stdout carry the usbip connection).
    #[command(hide = true)]
    UsbipRelay { busid: String },
    /// Load the bitstream onto the board over USB
    ///
    /// Loads the newest bitstream in the project (or --bit) over JTAG with openFPGALoader.
    /// Name an openFPGALoader --board or a --cable; Basys3 streams are recognized without
    /// one. Arguments after `--` go to openFPGALoader.
    Flash {
        /// Bitstream to flash (default: the newest .bit under out/, then build/).
        #[arg(long)]
        bit: Option<PathBuf>,
        /// Flash the newest bitstream this toolchain built (e.g. vivado, opensstore, openxc7).
        #[arg(long, conflicts_with = "bit")]
        toolchain: Option<String>,
        /// openFPGALoader board (sets the cable, and the die a known board's stream is
        /// adapted to).
        #[arg(long, conflicts_with = "cable")]
        board: Option<String>,
        /// openFPGALoader JTAG cable (e.g. digilent_hs2, ft2232); the device is found on
        /// the chain.
        #[arg(long)]
        cable: Option<String>,
        /// Project folder (default: current folder).
        #[arg(long)]
        project: Option<PathBuf>,
        /// Further openFPGALoader arguments (after `--`).
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Apply part-specific fixes an open-flow bitstream needs (in place); a no-op for
    /// parts that need none. The openxc7 flow runs it after bitgen.
    #[command(hide = true)]
    Bitfix {
        #[arg(long)]
        part: String,
        bit: PathBuf,
    },
    /// Fetch chip databases for more FPGA parts
    ///
    /// nextpnr chipdbs for devices outside the base image (the 35T and 50T).
    Chipdb {
        #[command(subcommand)]
        cmd: ChipdbCmd,
    },
    /// Install optional add-ons
    ///
    /// Optional tools packaged as Docker images.
    /// The `sta` add-on uses Vivado to check timing.
    Addon {
        #[command(subcommand)]
        cmd: AddonCmd,
    },
    /// Update shortshift and its toolchains (or roll back)
    ///
    /// Downloads the latest release's launcher (or --version X: that release's, to roll
    /// back), checks its sha256 and replaces this one; then reinstalls every installed
    /// toolchain, add-on and chip database whose packaged version changed, and removes the images and
    /// downloads nothing uses any more. Prints what changed. A home that is a git checkout
    /// updates from git instead.
    Update {
        /// Only say what would change.
        #[arg(long)]
        check: bool,
        /// Install this release (e.g. 0.1.0) instead of the latest: a rollback when older.
        #[arg(long, value_name = "X.Y.Z")]
        version: Option<String>,
        /// Git checkout homes: also `git pull --ff-only`.
        #[arg(long, short)]
        yes: bool,
        /// Skip the launcher; bring the toolchains in line with this launcher's pins.
        #[arg(long, hide = true)]
        repin_only: bool,
    },
    /// Remove shortshift from this machine
    ///
    /// Lists, then (after asking) removes: the Docker images shortshift installed, the
    /// home (~/.shortshift), the PATH lines install.sh added, the `ss` link and this
    /// launcher. Docker itself and the docker group stay. On Windows, shortshift.exe
    /// uninstalls (from PowerShell: `shortshift uninstall`).
    Uninstall {
        /// Do not ask.
        #[arg(long, short)]
        yes: bool,
        /// Leave the Docker images (when Docker is not running).
        #[arg(long)]
        keep_images: bool,
    },
}

#[derive(Subcommand)]
enum ChipdbCmd {
    /// Build a part's chipdb and unpack it into the home (e.g. xc7k480tffg1156-2). Builds
    /// fetch the one they need on first use; this is for doing it ahead of time.
    Install {
        part: String,
        /// The legacy nextpnr-xilinx family (openxc7 --flow legacy, opensstore) instead of
        /// the himbaechel one the openxc7 image reads.
        #[arg(long)]
        legacy: bool,
    },
    /// Show whether a part's chipdb is available.
    Status {
        part: String,
        /// The legacy nextpnr-xilinx family.
        #[arg(long)]
        legacy: bool,
    },
}

#[derive(Subcommand)]
enum AddonCmd {
    /// Install an add-on or a chip database (`ss addon list` names them).
    Install {
        /// `sta`, `openxc7-legacy`, or a chip database such as `chipdb-xc7k480t`.
        name: String,
        /// Build locally instead of downloading (add-ons; chip databases build when nothing
        /// is prepackaged).
        #[arg(long)]
        build_image: bool,
    },
    /// Remove an add-on or a chip database.
    Uninstall { name: String },
    /// List add-ons and chip databases, installed or not.
    List,
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Sweep the launcher-exposed option range for one project: build each point via
    /// `shortshift build`, record runtime (machine-stamped), then run + record the
    /// Vivado oracle reading per produced package.
    Collect {
        #[arg(long)]
        project: PathBuf,
        /// Collect a single point by its style label (placement-only | routing-reuse |
        /// fuzzy-routing | monolithic). monolithic-only skips the floorplan preamble,
        /// so plan-less designs are collectable. openxc7: `legacy` collects the legacy
        /// nextpnr-xilinx engine instead of himbaechel.
        #[arg(long)]
        only: Option<String>,
        /// Design parameter override, k=v — the collect prepares + builds THIS config
        /// variant (its own logical design id in the vault).
        #[arg(long = "param")]
        params: Vec<String>,
        /// Floorplan for the bind points (a normal path); keyed by engine content key.
        #[arg(long)]
        floorplan: Option<String>,
        /// Parallel oracle workers for the fmax readings (fmax analysis has no wall-clock stake;
        /// builds stay serial within a collect). Opensstore only; defaults to 4.
        #[arg(long)]
        oracle_jobs: Option<usize>,
        /// Which toolchain's range to collect (opensstore or openxc7).
        #[arg(long, value_enum, default_value = "openxc7")]
        toolchain: Toolchains,
        /// Oracle clock period in ns (a string — key material, never a float).
        #[arg(long, default_value = "10.0")]
        period: String,
        /// Pass --force to the oracle: re-measure past a memoized deterministic failure
        /// (e.g. after a fasm2bels environment fix). Readings append; nothing rewrites.
        #[arg(long)]
        force_oracle: bool,
        /// Build + measure a point even when its vault entry is already populated
        /// (>=1 runtime row AND >=1 trustworthy oracle fmax). Default: populated points
        /// are skipped (logged, never silent) — collection is idempotent.
        #[arg(long)]
        remeasure: bool,
        /// Custom knob deviation, name=value (repeatable) — recorded as option-point
        /// material (`knob.<name>`), its own build_id. Eligible names: the contract
        /// table's keyed bind knobs not owned by a style (`options-schema`). Requires
        /// --only naming a bind style.
        #[arg(long = "knob")]
        knobs: Vec<String>,
        /// mono-fp placement scope (union | per-gen) — requires --only mono-fp.
        /// SPLIT_BIND_CONFINE_REST may override the interspersed default. mono-fp is
        /// collected only when named; it is not part of the stock sweep.
        #[arg(long)]
        fp_scope: Option<String>,
        /// Also run the sta-fidelity gate on each oracle reading (host Vivado rebuilds a
        /// bitstream from the timed checkpoint; prjxray bit2fasm diffs it against
        /// nextpnr's). The verdict lands beside the reading; a FAIL fails the collect.
        /// Opensstore only.
        #[arg(long)]
        fidelity: bool,
    },
    /// Show the vault's data for one project (the human display path — the ONLY place a
    /// derived cold-bind may ever appear).
    Show {
        #[arg(long)]
        project: PathBuf,
    },
    /// Emit the vault's row projection as JSON (stdout) — the authoritative read model
    /// viewers consume instead of re-deriving identity from records and path hints.
    /// States what the engine DID at build time; tree-now checks stay viewer-side.
    Export {
        #[arg(long)]
        project: PathBuf,
    },
}

fn run() -> Result<(), String> {
    use Toolchains::*;

    // parsed first: `--version` and `--help` exit here without touching the home (update
    // asks a downloaded launcher for its version before installing it)
    let cli = Cli::parse();
    // runs as root through wsl.exe: no shortshift home is needed or made for it
    if let Some(Cmd::UsbipRelay { busid }) = &cli.command {
        std::process::exit(shortshift::usbip_relay::run(busid)?);
    }
    if let Some(Cmd::Completions { shell }) = &cli.command {
        completions(*shell, &mut std::io::stdout());
        return Ok(());
    }
    let home = ShortshiftHome::from_env()?;
    home.ensure_home()?;
    let Some(command) = cli.command else {
        // bare `shortshift`: the help, as a success (it is what a first try looks like)
        use clap::CommandFactory;
        Cli::command().print_help().map_err(|e| e.to_string())?;
        return Ok(());
    };
    match command {
        Cmd::Completions { .. } | Cmd::UsbipRelay { .. } => unreachable!("handled before opening the home"),
        Cmd::OptionsSchema => {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &shortshift::toolchain_stubs::opensstore_options_schema(&home)?
                )
                .expect("schema serializes")
            );
            return Ok(());
        }
        Cmd::List => {
            let default = home.get_default()?;
            let installed = home.installed();
            if installed.is_empty() {
                println!("no toolchains installed (use `shortshift install <toolchain>`)");
            }
            for name in installed {
                let mark = if Some(name) == default {
                    " (default)"
                } else {
                    ""
                };
                println!("{name}{mark}");
            }
        }
        Cmd::Default { name } => match name {
            Some(name) => {
                home.set_default(name)?;
                println!("default toolchain: {name}");
            }
            None => println!(
                "{}",
                home.get_default()?
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "(none)".into())
            ),
        },
        Cmd::Install {
            toolchain,
            branch,
            build_image,
            source,
            engine,
        } => match toolchain {
            Opensstore => {
                let engine = engine
                    .as_deref()
                    .map(shortshift::opensstore_driver::Engine::parse)
                    .transpose()?;
                let engine = opensstore::install(&home, branch.as_deref(), build_image, source, engine)?;
                default_chipdb(&home, engine.family(), build_image || source)?;
            }
            Vivado => {
                if engine.is_some() {
                    return Err("--engine is for opensstore".into());
                }
                vivado::install(&home)?
            }
            Openxc7 => {
                if engine.is_some() {
                    return Err("--engine is for opensstore (openxc7: --flow legacy at build)".into());
                }
                openxc7::install(&home, build_image)?;
                default_chipdb(&home, shortshift::chipdb::Family::Himbaechel, build_image)?;
            }
        },
        Cmd::Examples { dest } => {
            let dest = dest.unwrap_or_else(|| PathBuf::from("shortshift-examples"));
            let done = ShortshiftHome::copy_examples(&dest)?;
            println!("{}", done.summary(&dest));
            println!("next: cd {}/rca && shortshift sim", dest.display());
        }
        Cmd::Update { check, version, yes, repin_only } => {
            let version = version.as_deref().map(shortshift::release::Version::parse).transpose()?;
            shortshift::update::run(&home, &shortshift::update::Options { check, version, yes, repin_only })?;
        }
        Cmd::Uninstall { yes, keep_images } => shortshift::uninstall::run(&home, yes, keep_images)?,
        Cmd::Doctor => {
            if !shortshift::doctor::report(&home) {
                std::process::exit(1);
            }
        }
        Cmd::Setup { yes, with, without, decide } => {
            let mut opts = shortshift::setup::Options::new(yes, with, without)?;
            opts.decide = decide;
            if !shortshift::setup::run(&home, &opts)? {
                std::process::exit(1);
            }
        }
        Cmd::Sim { project, verbose } => {
            let project = match project {
                Some(p) => p,
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            exit_noting_docker(shortshift::sim::sim(&home, &project, verbose)?);
        }
        Cmd::View { view, module, project } => {
            let project = match project {
                Some(p) => p,
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            for f in shortshift::views::view(&home, &project, &view, module.as_deref())? {
                println!("{}", f.display());
            }
        }
        Cmd::Lsp { server: _ } => {
            let project = std::env::current_dir().map_err(|e| e.to_string())?;
            std::process::exit(shortshift::run::lsp(&home, &project)?);
        }
        Cmd::Run { project, cmd } => {
            let project = match project {
                Some(p) => p,
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            exit_noting_docker(shortshift::run::run(&home, &project, &cmd)?);
        }
        Cmd::Flash { bit, toolchain, board, cable, project, extra } => {
            let project = match project {
                Some(p) => p,
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            use shortshift::flash::Target;
            let target = board.map(Target::Board).or(cable.map(Target::Cable));
            shortshift::flash::flash(&home, &project, bit.as_deref(), toolchain.as_deref(), target, &extra)?;
        }
        Cmd::Bitfix { part, bit } => {
            if let Some(msg) = shortshift::bitfix::fix_file(&part, &bit)? {
                println!("[bitfix] {}: {msg}", bit.display());
            }
        }
        Cmd::Chipdb { cmd } => match cmd {
            ChipdbCmd::Install { part, legacy } => {
                let family = chipdb_family(legacy);
                let (dir, sha) = shortshift::chipdb::install_in(&home, &part, family)?;
                println!("chipdb {} installed in {} (sha256 {sha})", shortshift::chipdb::package_name(&part, family), dir.display());
            }
            ChipdbCmd::Status { part, legacy } => match shortshift::chipdb::require_in(&home, &part, chipdb_family(legacy)) {
                Ok((dir, sha)) => println!("{}: installed in {} (sha256 {sha})", shortshift::chipdb::package_name(&part, chipdb_family(legacy)), dir.display()),
                Err(e) => return Err(e),
            },
        },
        Cmd::Addon { cmd } => match cmd {
            AddonCmd::Install { name, build_image } => {
                if let Some(p) = find_chipdb(&home, &name)? {
                    let (dir, sha) = shortshift::chipdb::ensure_in(&home, &p.stem, p.family, true)?;
                    println!("{name} installed in {} (sha256 {sha})", dir.display());
                } else {
                    let img = shortshift::images::install_addon(&home, &name, build_image)?;
                    println!("add-on {name} installed: {} ({})", img.reference, img.image_id);
                }
            }
            AddonCmd::Uninstall { name } => {
                let removed = if let Some(p) = find_chipdb(&home, &name)? {
                    shortshift::chipdb::uninstall(&home, &p)?
                } else if shortshift::images::ADDONS.contains(&name.as_str()) {
                    shortshift::images::uninstall_addon(&home, &name)?
                } else {
                    return Err(format!("unknown add-on or chip database {name:?}; see `ss addon list`"));
                };
                println!("{name}: {}", if removed { "removed" } else { "was not installed" });
            }
            AddonCmd::List => {
                let how = |pre: bool| if pre { "prepackaged" } else { "builds locally" };
                println!("Add-ons (`ss addon install <name>`):");
                let pins = shortshift::images::pins(&home)?;
                for name in shortshift::images::ADDONS {
                    let state = match shortshift::images::addon_installed(&home, name)? {
                        Some(_) => "installed",
                        None => "not installed",
                    };
                    let pre = pins.get(*name).is_some_and(shortshift::images::prepackaged);
                    println!("  {name:<28} {state:<14} {}", how(pre));
                }
                println!("Chip databases (builds fetch the one they need on first use):");
                for p in shortshift::chipdb::packages_from(&pins) {
                    let state = if shortshift::chipdb::package_installed(&home, &p) { "installed" } else { "not installed" };
                    println!("  {:<28} {state:<14} {}", p.name, how(p.prepackaged));
                }
            }
        },
        Cmd::Vault { cmd } => match cmd {
            VaultCmd::Collect {
                project,
                only,
                params,
                floorplan,
                oracle_jobs,
                toolchain,
                period,
                force_oracle,
                remeasure,
                knobs,
                fp_scope,
                fidelity,
            } => match toolchain {
                Opensstore => {
                    let overrides = assignments(&params, "--param")?;
                    let knob_map = assignments(&knobs, "--knob")?;
                    shortshift::vault::collect::collect_opensstore(
                        &home,
                        &project,
                        &period,
                        force_oracle,
                        remeasure,
                        only.as_deref(),
                        &overrides,
                        floorplan.as_deref(),
                        oracle_jobs.unwrap_or(4),
                        &knob_map,
                        fp_scope.as_deref(),
                        fidelity,
                    )?
                }
                Openxc7 if fidelity => {
                    return Err("--fidelity: opensstore collect only, for now".into());
                }
                Openxc7 => {
                    let opts = Openxc7CollectOptions {
                        params: &params,
                        knobs: &knobs,
                        floorplan: floorplan.as_deref(),
                        fp_scope: fp_scope.as_deref(),
                        only: only.as_deref(),
                        remeasure,
                        oracle_jobs,
                    };
                    opts.validate()?;
                    shortshift::vault::collect::collect_openxc7(
                        &home,
                        &project,
                        &period,
                        force_oracle,
                        opts.family(),
                    )?
                }
                other => {
                    return Err(format!(
                        "vault collect has no {other} adapter yet — opensstore and \
                             openxc7 exist (vivado is planned; asking is not an error of \
                             yours, the adapter just does not exist)"
                    ));
                }
            },
            VaultCmd::Show { project } => shortshift::vault::collect::show(&project)?,
            VaultCmd::Export { project } => shortshift::vault::export::run(&project)?,
        },
        Cmd::Build {
            verbose,
            toolchain,
            project,
            flow,
            fp_scope,
            floorplan,
            params,
            make_args,
            cache,
        } => {
            // which toolchain?
            let (name, _dir) = home.resolve(toolchain)?;

            // which project?
            let cwd = match project {
                Some(p) => p
                    .canonicalize()
                    .map_err(|e| format!("cannot resolve {}: {e}", p.display()))?,
                None => std::env::current_dir().map_err(|e| format!("cannot read cwd: {e}"))?,
            };

            // Arbitrated toolchains: declaration in, composed make out.
            // --floorplan is a normal CLI path (cwd-relative or absolute); absolutize
            // once for make. The vault's key is the engine-computed CONTENT key, so
            // the spelling here is transport only.
            let floorplan = floorplan
                .as_deref()
                .map(shortshift::arbitrate::resolve_floorplan)
                .transpose()?;
            let overrides = assignments(&params, "--param")?;
            let decl = shortshift::design_decl::DesignDecl::load(&cwd)?;
            // resolved params computed unconditionally: they also label the vault
            // design entry (params.json annotation — viewer config disambiguation).
            let resolved_params = decl.resolve_params(&overrides)?;
            let decl = if decl.prepare.is_some() || !overrides.is_empty() {
                shortshift::arbitrate::run_prepare(&cwd, &decl, &resolved_params, shortshift::run::image(&home).ok().as_deref())?
            } else {
                decl
            };
            // the open toolchains read the part's chipdb package: fetch it on first use, in
            // the family the engine reads
            let openxc7_family = match name {
                Openxc7 => Some(shortshift::chipdb::openxc7_family(flow.as_deref())?),
                _ => None,
            };
            if let Some(family) = openxc7_family {
                // a himbaechel package is generated from the installed image: check it first
                shortshift::images::openxc7_image(&home, family)?;
                shortshift::chipdb::ensure_in(&home, &decl.part, family, false)?;
            } else if name == Opensstore {
                let engine = shortshift::opensstore_driver::Engine::installed(&home)?;
                shortshift::chipdb::ensure_in(&home, &decl.part, engine.family(), false)?;
            }
            let plan = shortshift::arbitrate::compose(
                &home,
                name,
                flow.as_deref(),
                floorplan.as_deref(),
                fp_scope.as_deref(),
                &cwd,
                &decl,
            )?;
            // mono-fp's point (scope, confine_rest from env, floorplan) is checked by
            // the engine before any tool runs, so a bad spelling fails here
            if name == Opensstore {
                shortshift::vault::adapter::precheck(
                    &home,
                    &cwd,
                    flow.as_deref().unwrap_or("mono"),
                    &decl,
                    floorplan.as_deref(),
                    fp_scope.as_deref(),
                )?;
            }
            let mut plan = plan;
            if let Some(family) = openxc7_family {
                plan.vars.push((
                    "OPENXC7_IMAGE".into(),
                    shortshift::images::openxc7_image(&home, family)?,
                ));
            }
            // spawn-and-wait (not exec): every ss build records runtime into the vault
            // afterwards (vault::auto: every toolchain, every invocation; off the
            // measurement host the record is loudly skipped).
            let flow_name = match name {
                Opensstore => flow.clone().unwrap_or_else(|| "bind".into()), // split, as in arbitrate
                Openxc7 => shortshift::chipdb::openxc7_flow_name(
                    openxc7_family.expect("openxc7 has a family"),
                )
                .to_string(),
                other => other.to_string(),
            };
            // Cleared OUTSIDE the timed region: wiping a cache is not build work, and
            // folding it into wall_s would tax the cold row for the wipe it needed.
            let cleared = cache.apply(&cwd)?;
            if !cleared.is_empty() {
                println!("[cache] {}: cleared {}", cache.as_str(), cleared.join(" "));
            }
            let log_path = format!("build/{name}/build.log");
            let mut output = shortshift::tool_output::Runner::new(&cwd, &log_path, verbose)?;
            let t0 = std::time::Instant::now();
            let status = if name == Opensstore {
                // opensstore states its execution contract in a runtime.toml too
                opensstore_driver::build(&home, &cwd, &plan, &make_args, &mut output)?
            } else {
                let mut cmd = Command::new("make");
                for mk in &plan.makefiles {
                    cmd.arg("-f").arg(mk);
                }
                cmd.arg(&plan.target).current_dir(&cwd);
                for (k, v) in &plan.vars {
                    cmd.arg(format!("{k}={v}"));
                }
                for a in &make_args {
                    cmd.arg(a);
                }
                output.run(&mut cmd, "build", None, &decl.top, &decl.part, false, false, &mut std::io::stdout())?
            };
            let wall_s = t0.elapsed().as_secs_f64();
            let outcome = if status.success() {
                shortshift::vault::model::RunOutcome::Ok
            } else {
                // an ENGINE failure is a result (pass/fail is a measured axis) —
                // record it so the vault table shows "failed", not "not attempted".
                shortshift::vault::model::RunOutcome::Failed { rc: status.code() }
            };
            let recorded = shortshift::vault::auto::record_ss_build(
                &home,
                &cwd,
                name,
                &flow_name,
                floorplan.as_deref(),
                fp_scope.as_deref(),
                &decl,
                &resolved_params,
                wall_s,
                outcome,
                cache,
            );
            if !status.success() {
                // a recording error must never mask the build failure itself
                let note = match recorded {
                    Ok(()) => "recorded as a failed run".to_string(),
                    Err(e) => {
                        eprintln!("[vault] WARN: failed run NOT recorded: {e}");
                        "failed run NOT recorded (see warning)".to_string()
                    }
                };
                return Err(format!("build failed (rc={:?}) — {note}", status.code()));
            }
            let bit = format!("build/{name}/{}.bit", decl.top);
            if cwd.join(&bit).is_file() {
                println!("{}", shortshift::style::done_line("build", Some(&bit), &[("log", &log_path)]));
            } else {
                println!("{}", shortshift::style::done_line("build", None, &[("log", &log_path)]));
            }
            // the build itself succeeded: a recording problem is a warning, not a failure
            if let Err(e) = recorded {
                eprintln!("[vault] run not recorded: {e}");
            }
            return Ok(());
        }
    }
    Ok(())
}

fn main() {
    if let Err(message) = run() {
        eprintln!("shortshift: {message}");
        print_docker_note();
        std::process::exit(1);
    }
}

/// A failed command whose cause is Docker (this login not in the docker group yet, or the
/// daemon stopped) gets doctor's diagnosis and fix under the tool's own error.
fn print_docker_note() {
    if let Some(note) = shortshift::doctor::docker_failure_note() {
        eprintln!("shortshift: {note}");
    }
}

fn exit_noting_docker(code: i32) -> ! {
    if code != 0 {
        print_docker_note();
    }
    std::process::exit(code)
}

fn chipdb_family(legacy: bool) -> shortshift::chipdb::Family {
    if legacy {
        shortshift::chipdb::Family::Legacy
    } else {
        shortshift::chipdb::Family::Himbaechel
    }
}

/// The open toolchains read chipdbs from packages (the images carry none): fetch the
/// default part's with the toolchain so the examples build straight away. A local build is
/// a compile, so it happens only when the install already compiles (`--build-image`,
/// `--source`); otherwise a missing prebuilt package is a note, not a failed install.
fn default_chipdb(
    home: &ShortshiftHome,
    family: shortshift::chipdb::Family,
    allow_build: bool,
) -> Result<(), String> {
    let part = shortshift::design_decl::DEFAULT_PART;
    match shortshift::chipdb::ensure_in(home, part, family, allow_build) {
        Ok((_, sha)) => println!("chipdb {} ready (sha256 {sha})", shortshift::chipdb::package_name(part, family)),
        Err(e) => println!("note: {e}"),
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/help_tests.rs"]
mod help_tests;

/// A chip database named as `ss addon list` shows it.
fn find_chipdb(home: &shortshift::ShortshiftHome, name: &str) -> Result<Option<shortshift::chipdb::Package>, String> {
    if !name.starts_with("chipdb-") {
        return Ok(None);
    }
    match shortshift::chipdb::packages(home)?.into_iter().find(|p| p.name == name) {
        Some(p) => Ok(Some(p)),
        None => Err(format!("unknown chip database {name:?}; see `ss addon list`")),
    }
}
