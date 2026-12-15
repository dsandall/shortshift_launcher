//! `shortshift setup` (Linux, macOS): walk doctor's checklist and offer to apply each fix,
//! then print doctor's report. The items mirror the Windows installer (windows_exe/): the
//! default toolchain, Visual Studio Code or VSCodium with language extensions, and the Surfer
//! waveform viewer; plus the examples. Docker is reported, not installed: on Linux that is
//! install.sh's job.
//!
//! The plan is a pure function of the detected [`Facts`], so it is tested per OS and
//! distro without touching the machine. Nothing runs `sudo` without printing the exact
//! command first.

use crate::ShortshiftHome;
use crate::style::*;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// What setup can do, in the order it does them. The names are the `--with`/`--without`
/// values.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, clap::ValueEnum)]
pub enum Item {
    /// The default openxc7 Docker toolchain (`toolchain` is accepted as an alias).
    #[value(name = "openxc7", alias = "toolchain")]
    Openxc7,
    /// The opensstore split-flow toolchain.
    Opensstore,
    /// Detection-only status for the user's Vivado (legacy flags cannot select it).
    Vivado,
    /// Visual Studio Code, and the language and waveform extensions.
    Code,
    /// VSCodium (VS Code from its open sources, extensions from Open VSX), instead of or
    /// beside VS Code.
    Codium,
    /// Surfer, the standalone waveform viewer app: only with `--with surfer` (the editors
    /// have Vaporview).
    Surfer,
    /// The example projects, copied into ~/ss-examples.
    Examples,
}

/// Items setup does only when named with `--with`: the extra tools beyond the course's.
pub const OPT_IN: [Item; 1] = [Item::Surfer];

pub const ITEMS: [Item; 7] = [Item::Openxc7, Item::Opensstore, Item::Vivado, Item::Code, Item::Codium, Item::Surfer, Item::Examples];

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Item::Openxc7 => "openxc7",
            Item::Opensstore => "opensstore",
            Item::Vivado => "Vivado",
            Item::Code => "VS Code",
            Item::Codium => "VSCodium",
            Item::Surfer => "Surfer",
            Item::Examples => "examples",
        }
    }
}

/// VS Code's setup extensions (a test checks these against editors.rs).
pub const EXTENSIONS: [&str; 3] = ["lramseyer.vaporview", "Hudson-River-Trading.vscode-slang", "tamasfe.even-better-toml"];
use crate::editors::Editor;

/// VSCodium, pinned: its release .deb from the project's GitHub, checked by SHA-256 (the
/// release's own `.sha256`). The Windows installer pins the same release.
const CODIUM_BASE: &str = "https://github.com/VSCodium/vscodium/releases/download/1.143.17232";
pub const CODIUM_DEB_AMD64: (&str, &str) =
    ("codium_1.143.17232_amd64.deb", "988330df203f4d2dbfb9ee0052a0356a27af7c0a2a7ff606424c531ae4a7b538");
pub const CODIUM_DEB_ARM64: (&str, &str) =
    ("codium_1.143.17232_arm64.deb", "7b0c60ea1592287d44669a63ac09092790f05bbd119e3bccc3f94d7722dcef79");
const CODIUM_DOWNLOAD: &str = "https://vscodium.com";

/// Surfer, pinned: the v0.7.0 release from the project's GitLab (project 42073614),
/// checked by SHA-256. The Windows installer pins the same release.
const SURFER_BASE: &str = "https://gitlab.com/api/v4/projects/42073614/packages/generic/surfer/v0.7.0";
pub const SURFER_LINUX: (&str, &str) =
    ("surfer_linux_v0.7.0.zip", "bfaa83a4b73e50ca3a4fd19d515b3beef34e781fa55765865bbcce696a183a4d");
pub const SURFER_MACOS_ARM: (&str, &str) =
    ("surfer_macos-aarch64_v0.7.0.zip", "ad19c7ae9e8a0e663a1edc01ac0a5f4993ec18ef55e76a1ad35541d4ecf222ed");
/// Where no release build exists (Intel macs, ARM Linux): build it with cargo.
pub const SURFER_CARGO: &str = "cargo install --locked --git https://gitlab.com/surfer-project/surfer --tag v0.7.0 surfer";

const VSCODE_DOWNLOAD: &str = "https://code.visualstudio.com/download";
const INSTALL_SH: &str = "curl -fsSL https://github.com/dsandall/shortshift_launcher/releases/latest/download/install.sh | sh";

// ---- options -------------------------------------------------------------------------------

#[derive(Default, Debug)]
pub struct Options {
    /// Take each item's default without asking.
    pub yes: bool,
    /// Do these without asking.
    pub with: Vec<Item>,
    /// Skip these without asking.
    pub without: Vec<Item>,
    /// Only ask, then print the answers as `--with …` / `--without …` (install.sh asks every
    /// question before its downloads, then runs setup with them). Docker counts as present:
    /// the installer sets it up between the two calls.
    pub decide: bool,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Answer {
    Yes,
    No,
    Ask,
}

impl Options {
    pub fn new(yes: bool, mut with: Vec<Item>, mut without: Vec<Item>) -> Result<Self, String> {
        // clap resolves aliases to the same typed item before conflict checking.
        with.sort();
        with.dedup();
        without.sort();
        without.dedup();
        if let Some(i) = with.iter().find(|i| without.contains(i)) {
            return Err(format!("{} is in both --with and --without", i.label()));
        }
        Ok(Options { yes, with, without, decide: false })
    }

    /// --without beats nothing (they cannot overlap), --with is yes, --yes takes the default,
    /// and otherwise the question is asked.
    /// Opt-in items ([`Item::Surfer`]) are never asked: only `--with` does them.
    pub fn decide(&self, item: Item, default: bool) -> Answer {
        if self.without.contains(&item) || (OPT_IN.contains(&item) && !self.with.contains(&item)) {
            Answer::No
        } else if self.with.contains(&item) || (self.yes && default) {
            Answer::Yes
        } else if self.yes {
            Answer::No
        } else {
            Answer::Ask
        }
    }
}

// ---- facts and the plan --------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    /// Debian, Ubuntu and their derivatives (apt).
    Debian,
    /// Arch and its derivatives (pacman; VS Code is in the AUR).
    Arch,
    OtherLinux,
    /// Linux under WSL: shortshift.exe's setup owns the Windows side (VS Code, Surfer).
    Wsl,
    Macos,
}

impl Os {
    pub fn from_platform(platform: &str, os_release: &str) -> Os {
        match platform {
            "macos" => Os::Macos,
            "wsl" => Os::Wsl,
            _ => {
                let ids = crate::doctor::distro_ids(os_release);
                let has = |id: &str| ids.split_whitespace().any(|w| w == id);
                if has("debian") || has("ubuntu") {
                    Os::Debian
                } else if has("arch") {
                    Os::Arch
                } else {
                    Os::OtherLinux
                }
            }
        }
    }
}

/// What setup looked at. Everything the plan depends on, and nothing else.
#[derive(Clone, Debug)]
pub struct Facts {
    pub os: Os,
    /// x86_64 (Linux) / Apple silicon (macOS): the CPUs Surfer has a release build for.
    pub release_cpu: bool,
    /// Docker usable, or the fix doctor gives.
    pub docker: Result<String, String>,
    /// The default openxc7 toolchain is installed.
    pub openxc7: bool,
    /// The optional opensstore split-flow toolchain is installed.
    pub opensstore: bool,
    /// Detected at setup startup; never an install action or selectable item.
    pub vivado: Option<crate::vivado_discovery::Detected>,
    pub code: Option<PathBuf>,
    /// Installed VS Code extensions, lowercased.
    pub extensions: Vec<String>,
    /// VSCodium's `codium` command.
    pub codium: Option<PathBuf>,
    /// Installed VSCodium extensions, lowercased.
    pub codium_extensions: Vec<String>,
    /// A native `surfer` (on PATH, or where setup puts it).
    pub surfer: Option<PathBuf>,
    pub brew: bool,
    /// `paru` or `yay`, when one is on PATH.
    pub aur_helper: Option<String>,
    /// stdin is a terminal, or /dev/tty can be opened as a terminal.
    pub terminal: bool,
    /// ~/ss-examples
    pub examples_dir: PathBuf,
    pub examples: bool,
    /// Where setup unpacks Surfer.
    pub surfer_dir: PathBuf,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    /// Run `shortshift <args>`.
    Shortshift(Vec<String>),
    /// Download Microsoft's .deb and `sudo apt install` it.
    AptDeb { url: String },
    /// The AUR helper owns its sudo and package review prompts.
    Aur { helper: String, package: String },
    /// `brew install --cask visual-studio-code`
    BrewCask(String),
    /// `code --install-extension` each.
    Extensions(Vec<String>),
    /// Download VSCodium's .deb, check its SHA-256, `sudo apt install` it.
    CodiumDeb { url: String, sha256: String },
    /// `codium --install-extension` each.
    CodiumExtensions(Vec<String>),
    /// Download, check, unpack into `dir`, link `surfer` next to shortshift.
    SurferZip { url: String, sha256: String, dir: PathBuf },
    CopyExamples(PathBuf),
    /// Setup will not run this one: say it.
    Print(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Step {
    /// Already in place.
    Done(String),
    /// Nothing setup can do here; say why.
    Note(String),
    Offer { question: String, default: bool, action: Action },
}

pub fn missing_extensions(installed: &[String]) -> Vec<String> {
    EXTENSIONS.iter().filter(|e| !installed.contains(&e.to_lowercase())).map(|e| e.to_string()).collect()
}

/// VSCodium's setup extensions (Open VSX has no Verible) not installed yet.
pub fn missing_codium_extensions(installed: &[String]) -> Vec<String> {
    Editor::Codium.extensions().iter().filter(|e| !installed.contains(&e.to_lowercase())).map(|e| e.to_string()).collect()
}

/// Docker is reported, never installed here.
pub fn docker_step(f: &Facts) -> Step {
    match &f.docker {
        Ok(detail) => Step::Done(detail.clone()),
        Err(fix) if matches!(f.os, Os::Debian | Os::Arch | Os::OtherLinux) => {
            Step::Note(format!("{fix}  (or let the installer set it up: {INSTALL_SH})"))
        }
        Err(fix) => Step::Note(fix.clone()),
    }
}

pub fn plan_item(item: Item, f: &Facts) -> Step {
    match item {
        Item::Openxc7 => {
            if f.openxc7 {
                Step::Done("openxc7 installed".into())
            } else if f.docker.is_err() {
                Step::Note("needs Docker first (above)".into())
            } else {
                Step::Offer {
                    question: "Install the openxc7 toolchain?".into(),
                    default: true,
                    action: Action::Shortshift(vec!["install".into(), "openxc7".into()]),
                }
            }
        }
        Item::Opensstore => {
            if f.opensstore {
                Step::Done("opensstore installed".into())
            } else if f.docker.is_err() {
                Step::Note("needs Docker first (above)".into())
            } else {
                Step::Offer {
                    question: "Install opensstore for split-flow builds?".into(),
                    default: false,
                    action: Action::Shortshift(vec!["install".into(), "opensstore".into()]),
                }
            }
        }
        Item::Vivado => {
            let status = crate::vivado_discovery::status(f.vivado.as_ref());
            if f.vivado.is_some() { Step::Done(status) } else { Step::Note(status) }
        },
        Item::Code => plan_code(f),
        Item::Codium => plan_codium(f),
        Item::Surfer => plan_surfer(f),
        Item::Examples => {
            if f.examples {
                Step::Done(format!("in {}", tilde(&f.examples_dir)))
            } else {
                Step::Offer {
                    question: format!("Copy the example projects into {}?", tilde(&f.examples_dir)),
                    default: true,
                    action: Action::CopyExamples(f.examples_dir.clone()),
                }
            }
        }
    }
}

fn plan_code(f: &Facts) -> Step {
    if f.os == Os::Wsl {
        return Step::Note("VS Code runs on Windows: shortshift.exe's setup installs it".into());
    }
    if f.code.is_some() {
        let missing = missing_extensions(&f.extensions);
        if missing.is_empty() {
            return Step::Done("installed, with the slang, Vaporview and TOML extensions".into());
        }
        return Step::Offer {
            question: format!("Add the VS Code language and waveform extensions ({})?", missing.join(", ")),
            default: true,
            action: Action::Extensions(missing),
        };
    }
    let (question, action) = match f.os {
        // Microsoft's .deb over the snap: the same package on Debian (no snapd) and
        // Ubuntu, and it adds Microsoft's apt repository, so `apt upgrade` updates it.
        Os::Debian => {
            let arch = if f.release_cpu { "x64" } else { "arm64" };
            let url = format!("https://code.visualstudio.com/sha/download?build=stable&os=linux-deb-{arch}");
            (
                "Install Visual Studio Code (Microsoft's .deb, with `sudo apt install`)?".to_string(),
                Action::AptDeb { url },
            )
        }
        Os::Arch => aur_plan(f, "Visual Studio Code", "visual-studio-code-bin", "code"),
        Os::Macos if f.brew => (
            "Install Visual Studio Code (`brew install --cask visual-studio-code`)?".into(),
            Action::BrewCask("visual-studio-code".into()),
        ),
        _ => (
            "Show where to get Visual Studio Code?".into(),
            Action::Print(format!(
                "download it from {VSCODE_DOWNLOAD}, then `shortshift setup --with code` adds its extensions"
            )),
        ),
    };
    Step::Offer { question, default: false, action }
}

fn plan_codium(f: &Facts) -> Step {
    if f.os == Os::Wsl {
        return Step::Note("VSCodium runs on Windows: shortshift.exe's setup installs it".into());
    }
    if f.codium.is_some() {
        let missing = missing_codium_extensions(&f.codium_extensions);
        if missing.is_empty() {
            return Step::Done("installed, with the slang, Vaporview and TOML extensions".into());
        }
        return Step::Offer {
            question: format!("Add the VSCodium language and waveform extensions ({})?", missing.join(", ")),
            default: true,
            action: Action::CodiumExtensions(missing),
        };
    }
    let (question, action) = match f.os {
        Os::Debian => {
            let (file, sha) = if f.release_cpu { CODIUM_DEB_AMD64 } else { CODIUM_DEB_ARM64 };
            (
                "Install the VSCodium code editor with `sudo apt install`?".to_string(),
                Action::CodiumDeb { url: format!("{CODIUM_BASE}/{file}"), sha256: sha.into() },
            )
        }
        Os::Arch => aur_plan(f, "VSCodium", "vscodium-bin", "codium"),
        Os::Macos if f.brew => (
            "Install VSCodium (`brew install --cask vscodium`)?".into(),
            Action::BrewCask("vscodium".into()),
        ),
        _ => (
            "Show where to get VSCodium?".into(),
            Action::Print(format!(
                "install it from Flathub (`flatpak install flathub com.vscodium.codium`) or {CODIUM_DOWNLOAD}, \
                 then `shortshift setup --with codium` adds its extensions"
            )),
        ),
    };
    // VSCodium is the editor shortshift suggests; VS Code stays a choice (default no)
    Step::Offer { question, default: true, action }
}

fn aur_plan(f: &Facts, name: &str, package: &str, item: &str) -> (String, Action) {
    if let Some(helper) = &f.aur_helper
        && f.terminal
    {
        return (
            format!("Install {name} from the AUR (`{helper} -S {package}`)?"),
            Action::Aur { helper: helper.clone(), package: package.into() },
        );
    }
    let helper = f.aur_helper.as_deref().unwrap_or("paru");
    (
        format!("Show how to install {name}?"),
        Action::Print(format!(
            "{name} is in the AUR. Setup needs paru or yay and a terminal to install it. Run\n      \
             {helper} -S {package}\n    then `shortshift setup --with {item}` adds its extensions."
        )),
    )
}

fn plan_surfer(f: &Facts) -> Step {
    if f.os == Os::Wsl {
        return Step::Note("Surfer runs on Windows: shortshift.exe's setup installs it".into());
    }
    if let Some(p) = &f.surfer {
        return Step::Done(tilde(p));
    }
    let zip = match (f.os, f.release_cpu) {
        (Os::Macos, true) => Some(SURFER_MACOS_ARM),
        (Os::Debian | Os::Arch | Os::OtherLinux, true) => Some(SURFER_LINUX),
        _ => None,
    };
    match zip {
        Some((file, sha)) => Step::Offer {
            question: format!(
                "Install Surfer v0.7.0, a standalone waveform viewer app, into {}?",
                tilde(&f.surfer_dir)
            ),
            default: false,
            action: Action::SurferZip {
                url: format!("{SURFER_BASE}/{file}"),
                sha256: sha.into(),
                dir: f.surfer_dir.clone(),
            },
        },
        None => Step::Note(format!("Surfer has no release build for this CPU; build it with\n      {SURFER_CARGO}")),
    }
}

// ---- detection -----------------------------------------------------------------------------

pub fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// `~/x` for a path under $HOME.
pub fn tilde(p: &Path) -> String {
    match p.strip_prefix(home_dir()) {
        Ok(rest) if !home_dir().as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => p.display().to_string(),
    }
}

/// VS Code's `code` command: on PATH, or (macOS) inside the app when its "Install 'code'
/// command in PATH" was never run.
pub fn code_path() -> Option<PathBuf> {
    on_path("code").or_else(|| {
        let app = PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code");
        (cfg!(target_os = "macos") && app.is_file()).then_some(app)
    })
}

/// VSCodium's `codium` command: on PATH, or (macOS) inside the app.
pub fn codium_path() -> Option<PathBuf> {
    on_path("codium").or_else(|| {
        let app = PathBuf::from("/Applications/VSCodium.app/Contents/Resources/app/bin/codium");
        (cfg!(target_os = "macos") && app.is_file()).then_some(app)
    })
}

pub fn installed_extensions(code: &Path) -> Vec<String> {
    Command::new(code)
        .arg("--list-extensions")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_lowercase()).collect())
        .unwrap_or_default()
}

/// Where setup unpacks Surfer: inside the shortshift home, so uninstall owns it.
pub fn surfer_dir(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("tools/surfer")
}

/// `manager/setup-installed.txt`: what setup itself installed, one key per line, so
/// `shortshift uninstall` offers only those (it reads this before removing the home).
/// The editor keys are `vscode` and `vscodium` (apt on Debian/Ubuntu, AUR on Arch,
/// brew on macOS). Other keys include `surfer-extension` and `surfer-app`
/// ([`surfer_dir`] plus the `surfer` symlink into it next to the shortshift binary).
pub fn record_path(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("manager/setup-installed.txt")
}

/// The record keys an action that succeeded adds.
pub fn record_keys(action: &Action) -> Vec<&'static str> {
    match action {
        Action::BrewCask(c) if c == "vscodium" => vec!["vscodium"],
        Action::AptDeb { .. } | Action::BrewCask(_) => vec!["vscode"],
        Action::CodiumDeb { .. } => vec!["vscodium"],
        Action::Aur { package, .. } if package == "vscodium-bin" => vec!["vscodium"],
        Action::Aur { package, .. } if package == "visual-studio-code-bin" => vec!["vscode"],
        Action::SurferZip { .. } => vec!["surfer-app"],
        _ => vec![],
    }
}

/// The record with `keys` added: sorted, no repeats, other lines kept.
pub fn record_with(text: &str, keys: &[&str]) -> String {
    let mut v: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).chain(keys.iter().copied()).collect();
    v.sort();
    v.dedup();
    v.iter().map(|k| format!("{k}\n")).collect()
}

fn record(home: &ShortshiftHome, action: &Action) {
    let keys = record_keys(action);
    if keys.is_empty() {
        return;
    }
    let p = record_path(home);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    if let Err(e) = std::fs::write(&p, record_with(&old, &keys)) {
        println!("    note: cannot write {} ({e}); uninstall will not offer this", p.display());
    }
}

pub fn surfer_path(home: &ShortshiftHome) -> Option<PathBuf> {
    on_path("surfer").or_else(|| Some(surfer_dir(home).join("surfer")).filter(|p| p.is_file()))
}

impl Facts {
    pub fn detect(home: &ShortshiftHome) -> Facts {
        let plat = crate::doctor::platform();
        let os = Os::from_platform(plat, &std::fs::read_to_string("/etc/os-release").unwrap_or_default());
        let (ok, detail, fix) = crate::doctor::docker_check(plat);
        let code = code_path();
        let extensions = code.as_deref().map(installed_extensions).unwrap_or_default();
        let codium = codium_path();
        let codium_extensions = codium.as_deref().map(installed_extensions).unwrap_or_default();
        let examples_dir = home_dir().join("ss-examples");
        Facts {
            os,
            release_cpu: cfg!(any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(not(target_os = "macos"), target_arch = "x86_64")
            )),
            docker: if ok { Ok(detail) } else { Err(fix.unwrap_or(detail)) },
            openxc7: crate::images::installed(home, crate::toolchain_stubs::Toolchains::Openxc7)
                .ok()
                .flatten()
                .is_some(),
            opensstore: crate::images::installed(home, crate::toolchain_stubs::Toolchains::Opensstore)
                .ok()
                .flatten()
                .is_some(),
            vivado: if matches!(os, Os::Debian | Os::Arch | Os::OtherLinux | Os::Wsl) {
                crate::vivado_discovery::Search::linux().discover().into_iter().next()
            } else { None },
            code,
            extensions,
            codium,
            codium_extensions,
            surfer: surfer_path(home),
            brew: on_path("brew").is_some(),
            aur_helper: ["paru", "yay"].iter().find(|h| on_path(h).is_some()).map(|h| h.to_string()),
            terminal: std::io::stdin().is_terminal() || aur_tty().is_some(),
            examples: examples_dir.exists(),
            examples_dir,
            surfer_dir: surfer_dir(home),
        }
    }
}

// ---- running -------------------------------------------------------------------------------

/// Where answers come from: stdin when it is a terminal, else the controlling terminal
/// (`curl … | sh` runs the installer with stdin on the pipe), else nowhere, and every
/// question takes its default. Questions go to stderr in decide mode (stdout carries the
/// answers there).
pub struct Prompt {
    tty: Option<std::io::BufReader<std::fs::File>>,
    stdin: bool,
    to_stderr: bool,
}

impl Prompt {
    pub fn open(to_stderr: bool) -> Prompt {
        let stdin = std::io::stdin().is_terminal();
        let tty = if stdin { None } else { std::fs::File::open("/dev/tty").ok().map(std::io::BufReader::new) };
        Prompt { tty, stdin, to_stderr }
    }

    fn say(&self, text: &str) {
        if self.to_stderr {
            eprint!("{text}");
            let _ = std::io::stderr().flush();
        } else {
            print!("{text}");
            let _ = std::io::stdout().flush();
        }
    }

    /// Ask a yes/no question; Enter takes the default.
    pub fn ask(&mut self, question: &str, default: bool) -> bool {
        if !self.stdin && self.tty.is_none() {
            self.say(&format!("{question} {}\n", dim(if default { "yes (no terminal: the default)" } else { "no (no terminal: the default)" })));
            return default;
        }
        self.say(&format!("{question} {} ", cyan(if default { "[Y/n]" } else { "[y/N]" })));
        let mut a = String::new();
        let read = match &mut self.tty {
            Some(t) => t.read_line(&mut a),
            None => std::io::stdin().lock().read_line(&mut a),
        };
        if read.is_err() {
            return default;
        }
        parse_answer(&a, default)
    }
}

/// y/Y yes, n/N no, anything else (Enter) the default.
pub fn parse_answer(a: &str, default: bool) -> bool {
    match a.trim().chars().next() {
        Some('y' | 'Y') => true,
        Some('n' | 'N') => false,
        _ => default,
    }
}

/// Say a command, then run it with the terminal attached.
fn run_shown(program: &str, args: &[&str]) -> Result<(), String> {
    println!("    {} {program} {}", dim("running:"), args.join(" "));
    let mut c = Command::new(program);
    if program.ends_with("code") || program.ends_with("codium") {
        c.env("NODE_OPTIONS", "--no-deprecation"); // VS Code's CLI prints a Node deprecation warning
    }
    let st = c.args(args).status().map_err(|e| format!("cannot run {program}: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("`{program} {}` failed ({st})", args.join(" "))) }
}

fn curl(url: &str, to: &Path) -> Result<(), String> {
    let to = to.to_str().ok_or("temp path is not UTF-8")?;
    // the progress bar only on a terminal; a log gets curl's errors alone
    let progress = if std::io::stdout().is_terminal() { "--progress-bar" } else { "-sS" };
    run_shown("curl", &["-fL", "--retry", "3", progress, "-o", to, url])
}

/// A private scratch dir under the system temp dir, removed on drop.
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Scratch, String> {
        let d = std::env::temp_dir().join(format!("shortshift-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
        Ok(Scratch(d))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unzip(zip: &Path, dir: &Path) -> Result<(), String> {
    let (z, d) = (zip.to_str().ok_or("bad path")?, dir.to_str().ok_or("bad path")?);
    // bsdtar: libarchive's, on every Arch (pacman needs it) and macOS
    let tries: [(&str, Vec<&str>); 4] = [
        ("unzip", vec!["-o", "-q", z, "-d", d]),
        ("bsdtar", vec!["-xf", z, "-C", d]),
        ("ditto", vec!["-x", "-k", z, d]),
        ("python3", vec!["-m", "zipfile", "-e", z, d]),
    ];
    for (prog, args) in tries {
        if on_path(prog).is_some() {
            let st = Command::new(prog).args(&args).status().map_err(|e| format!("cannot run {prog}: {e}"))?;
            return if st.success() { Ok(()) } else { Err(format!("{prog} could not unpack {z} ({st})")) };
        }
    }
    Err("nothing here unpacks a .zip: install unzip (e.g. `sudo apt install unzip`), then `shortshift setup --with surfer`".into())
}

fn install_surfer(url: &str, sha256: &str, dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Scratch::new()?;
    let zip = tmp.0.join("surfer.zip");
    curl(url, &zip)?;
    let got = svelab::sha256_file(&zip).map_err(|e| format!("cannot read {}: {e}", zip.display()))?;
    if got != sha256 {
        return Err(format!("the downloaded Surfer does not match its pinned SHA-256 (got {got})"));
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    unzip(&zip, dir)?;
    for exe in ["surfer", "surver"] {
        let p = dir.join(exe);
        if p.is_file() {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("cannot chmod {}: {e}", p.display()))?;
        }
    }
    let target = dir.join("surfer");
    if !target.is_file() {
        return Err(format!("no surfer in the release zip (looked in {})", dir.display()));
    }
    // link it next to shortshift, which is on PATH
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let bin = me.parent().ok_or("shortshift has no folder")?;
    let link = bin.join("surfer");
    match std::fs::symlink_metadata(&link) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&link).map_err(|e| e.to_string())?,
        Ok(_) => {
            println!("    {} is another surfer; left alone. This one: {}", link.display(), target.display());
            return Ok(());
        }
        Err(_) => {}
    }
    std::os::unix::fs::symlink(&target, &link).map_err(|e| format!("cannot link {}: {e}", link.display()))?;
    println!("    Surfer is in {}; `surfer build/<name>.vcd` opens a waveform.", tilde(dir));
    Ok(())
}

fn install_code_deb(url: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Scratch::new()?;
    // apt reads the file as its sandbox user: make it readable
    let _ = std::fs::set_permissions(&tmp.0, std::fs::Permissions::from_mode(0o755));
    let deb = tmp.0.join("code.deb");
    curl(url, &deb)?;
    let pkg = Command::new("dpkg-deb").arg("-f").arg(&deb).arg("Package").output().map_err(|e| e.to_string())?;
    if String::from_utf8_lossy(&pkg.stdout).trim() != "code" {
        return Err("the download is not Microsoft's `code` package".into());
    }
    let deb = deb.to_str().ok_or("temp path is not UTF-8")?;
    let root = Command::new("id").arg("-u").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0");
    if root { run_shown("apt", &["install", "-y", deb]) } else { run_shown("sudo", &["apt", "install", "-y", deb]) }
}

fn install_codium_deb(url: &str, sha256: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Scratch::new()?;
    // apt reads the file as its sandbox user: make it readable
    let _ = std::fs::set_permissions(&tmp.0, std::fs::Permissions::from_mode(0o755));
    let deb = tmp.0.join("codium.deb");
    curl(url, &deb)?;
    let got = svelab::sha256_file(&deb).map_err(|e| format!("cannot read {}: {e}", deb.display()))?;
    if got != sha256 {
        return Err(format!("the VSCodium download failed its integrity check; run `shortshift setup --with codium` to retry"));
    }
    let deb = deb.to_str().ok_or("temp path is not UTF-8")?;
    let root = Command::new("id").arg("-u").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0");
    if root { run_shown("apt", &["install", "-y", deb]) } else { run_shown("sudo", &["apt", "install", "-y", deb]) }
}

/// The editor's user settings.json on this OS.
fn editor_settings_path(e: Editor) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home_dir().join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home_dir().join(".config"), PathBuf::from)
    };
    base.join(e.config_dir_name()).join("User/settings.json")
}

/// The settings both editors get ([`crate::editors::editor_settings`], the Windows
/// installer's too), with shortshift.toml's schema in the shortshift home. The student's
/// own values stay. Optional: a failure is a note.
/// Remove the extensions slang replaces ([`Editor::RETIRED_EXTENSIONS`]) when installed.
fn retire_extensions(cli: &str) {
    let installed = Command::new(cli).arg("--list-extensions").output().map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase()).unwrap_or_default();
    for x in Editor::RETIRED_EXTENSIONS {
        if installed.lines().any(|l| l.trim() == x.to_lowercase()) {
            let _ = run_shown(cli, &["--uninstall-extension", x]);
        }
    }
}

fn write_editor_settings(home: &ShortshiftHome, e: Editor) {
    let schema = home.state_root().join("shortshift.schema.json");
    if let Err(err) = std::fs::create_dir_all(home.state_root()).and_then(|()| std::fs::write(&schema, crate::SHORTSHIFT_SCHEMA)) {
        println!("    note: cannot write {} ({err})", schema.display());
    }
    let p = editor_settings_path(e);
    write_editor_tasks(&p.with_file_name("tasks.json"));
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let mut want = crate::editors::editor_settings(e, &format!("file://{}", schema.display()));
    // the editor started from the desktop may not have ~/.local/bin on PATH, and the slang
    // extension wants a file: point it at this launcher by its full path
    if let Ok(me) = std::env::current_exe() {
        want.retain(|(k, _)| *k != "slang.path");
        want.push(("slang.path", serde_json::to_string(&me.display().to_string()).unwrap_or_default()));
    }
    match crate::editors::settings_with(&old, &want) {
        Some(new) => {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            match std::fs::write(&p, new) {
                Ok(()) => println!("    {}'s settings: no trust prompt, no welcome page or tips, shortshift.toml checked", e.name()),
                Err(err) => println!("    note: cannot write {} ({err})", p.display()),
            }
        }
        None if old.trim().is_empty() || old.trim_start().starts_with('{') => {}
        None => println!("    note: {} is not a plain settings object; setup left it alone", tilde(&p)),
    }
    if e == Editor::Codium {
        hide_codium_activity_items(&p);
    }
}

/// Run and Debug and Accounts out of VSCodium's activity bar ([`crate::editors::hide_activity_items`]),
/// only while VSCodium is closed.
fn hide_codium_activity_items(settings: &std::path::Path) {
    let running = ["codium", "vscodium", "VSCodium"].iter().any(|n| {
        Command::new("pgrep").args(["-x", n]).output().is_ok_and(|o| o.status.success())
    });
    if running {
        println!("    note: VSCodium is open, so Run and Debug and Accounts stay in its side bar; \
                  quit VSCodium and run `shortshift setup --with codium` to hide them");
        return;
    }
    match crate::editors::hide_activity_items(settings.parent().unwrap()) {
        Ok(()) => println!("    VSCodium: Run and Debug and Accounts hidden from the side bar"),
        Err(err) => println!("    note: cannot hide Run and Debug and Accounts ({err})"),
    }
}

/// User tasks sit beside settings, not in each project.
fn write_editor_tasks(p: &std::path::Path) {
    let result = (|| -> std::io::Result<()> {
        let old = match std::fs::read_to_string(p) {
            Ok(s) => s,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(err),
        };
        if let Some(new) = crate::editors::tasks_with(&old) {
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(p, new)?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        println!("    note: cannot write {} ({err}); run `shortshift setup` to retry", p.display());
    }
}

fn aur_tty() -> Option<std::fs::File> {
    std::fs::File::open("/dev/tty").ok().filter(|tty| tty.is_terminal())
}

/// False means instructions were printed; nothing was installed or should be recorded.
fn execute(action: &Action, home: &ShortshiftHome) -> Result<bool, String> {
    match action {
        Action::Aur { helper, package } => {
            let mut command = Command::new(helper);
            if !std::io::stdin().is_terminal() {
                let Some(tty) = aur_tty() else {
                    println!("    No terminal: run `{helper} -S --needed {package}` in a terminal, then `shortshift setup`.");
                    return Ok(false);
                };
                command.stdin(tty);
            }
            println!("    {} {helper} -S --needed {package}", dim("running:"));
            let status = command.args(["-S", "--needed", package.as_str()]).status()
                .map_err(|e| format!("cannot run {helper}: {e}; run `{helper} -S --needed {package}` in a terminal"))?;
            if status.success() { Ok(()) } else {
                Err(format!("`{helper} -S --needed {package}` failed ({status}); run `shortshift setup` to retry"))
            }
        }
        Action::Shortshift(args) => {
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            run_shown(me.to_str().ok_or("shortshift path is not UTF-8")?, &args)
        }
        Action::AptDeb { url } => install_code_deb(url),
        Action::BrewCask(cask) => run_shown("brew", &["install", "--cask", cask]),
        Action::Extensions(ext) => {
            let code = code_path().ok_or("VS Code's `code` command is not on PATH")?;
            let code = code.to_str().ok_or("code path is not UTF-8")?;
            retire_extensions(code);
            for e in ext {
                run_shown(code, &["--install-extension", e])?;
            }
            write_editor_settings(home, Editor::VsCode);
            Ok(())
        }
        Action::CodiumDeb { url, sha256 } => install_codium_deb(url, sha256),
        Action::CodiumExtensions(ext) => {
            let codium = codium_path().ok_or("VSCodium's `codium` command was not found; open a new terminal and run `shortshift setup --with codium`")?;
            let codium = codium.to_str().ok_or("codium path is not UTF-8")?;
            retire_extensions(codium);
            for e in ext {
                run_shown(codium, &["--install-extension", e])?;
            }
            write_editor_settings(home, Editor::Codium);
            Ok(())
        }
        Action::SurferZip { url, sha256, dir } => install_surfer(url, sha256, dir),
        Action::CopyExamples(dest) => {
            let done = ShortshiftHome::copy_examples(dest)?;
            println!("    {}; next: cd {}/rca && shortshift sim", done.summary(&PathBuf::from(tilde(dest))), tilde(dest));
            Ok(())
        }
        Action::Print(s) => {
            println!("    {s}");
            return Ok(false);
        }
    }
    .map(|()| true)
}

fn show(label: &str, step: &Step, bad: bool) {
    let name = format!("{label:<10}");
    match step {
        Step::Done(s) => println!("  {} {name} {s}", mark_ok()),
        Step::Note(s) => println!("  {} {name} {s}", if bad { mark_bad() } else { mark_skip() }),
        Step::Offer { .. } => {}
    }
}

/// What the facts will be once `item`'s accepted action has run, so the questions after it
/// match (VSCodium chosen: its extensions are asked about next). Only setup's own installs count; a
/// printed command (no AUR helper or terminal) installs nothing yet.
pub fn after(item: Item, action: &Action, f: &mut Facts) {
    match (item, action) {
        (Item::Code, Action::AptDeb { .. } | Action::BrewCask(_) | Action::Aur { .. }) => {
            f.code = Some(PathBuf::from("code"));
            f.extensions.clear();
        }
        (Item::Codium, Action::CodiumDeb { .. } | Action::BrewCask(_) | Action::Aur { .. }) => {
            f.codium = Some(PathBuf::from("codium"));
            f.codium_extensions.clear();
        }
        (Item::Openxc7, _) => f.openxc7 = true,
        (Item::Opensstore, _) => f.opensstore = true,
        (Item::Examples, _) => f.examples = true,
        _ => {}
    }
}

/// Every question, up front: the items to do. `ask` answers the ones options leave open.
pub fn choose(opts: &Options, facts: &Facts, ask: &mut dyn FnMut(Item, &str, bool) -> bool) -> Vec<Item> {
    let mut f = facts.clone();
    if opts.decide && f.docker.is_err() {
        f.docker = Ok("set up by the installer".into());
    }
    let mut chosen = Vec::new();
    for item in ITEMS {
        let Step::Offer { question, default, action } = plan_item(item, &f) else { continue };
        let yes = match opts.decide(item, default) {
            Answer::Yes => true,
            Answer::No => false,
            Answer::Ask => ask(item, &question, default),
        };
        if yes {
            after(item, &action, &mut f);
            chosen.push(item);
        }
    }
    chosen
}

/// Requested choices are not a work queue: already-complete and currently blocked
/// choices must survive the decide/replay boundary. This staged API does not execute.
#[derive(Debug, PartialEq, Eq)]
pub struct SelectionPlan {
    pub requested: Vec<Item>,
    pub pending: Vec<Item>,
}

pub fn selection_plan(opts: &Options, facts: &Facts, ask: &mut dyn FnMut(Item, &str, bool) -> bool) -> SelectionPlan {
    let requested = ITEMS.into_iter().filter(|&item| {
        // Vivado is a read-only detected state, even when old scripts pass flags.
        if item == Item::Vivado { return facts.vivado.is_some(); }
        let default = matches!(item, Item::Openxc7 | Item::Codium | Item::Examples);
        match opts.decide(item, default) {
            Answer::Yes => true,
            Answer::No => false,
            Answer::Ask => {
                // Installed choices keep their selection without another question.
                if matches!(plan_item(item, facts), Step::Done(_)) { return default; }
                let question = match item {
                    Item::Openxc7 => "Select openxc7 (install its Docker toolchain)?",
                    Item::Opensstore => "Select opensstore for split-flow builds?",
                    Item::Vivado => unreachable!("Vivado is never a question"),
                    Item::Code => "Select Visual Studio Code and its extensions/settings?",
                    Item::Codium => "Select VSCodium and its extensions/settings?",
                    Item::Surfer => "Select the Surfer app?",
                    Item::Examples => "Copy the example projects?",
                };
                ask(item, question, default)
            }
        }
    }).collect::<Vec<_>>();
    let pending = requested.iter().copied()
        .filter(|&item| matches!(plan_item(item, facts), Step::Offer { .. })).collect();
    SelectionPlan { requested, pending }
}

/// The answers as setup's own flags, for `setup --decide`: every item is in one list.
pub fn decide_line(chosen: &[Item]) -> String {
    let names = |want: bool| -> Vec<String> {
        ITEMS.iter().filter(|i| chosen.contains(i) == want)
            .map(|i| clap::ValueEnum::to_possible_value(i).unwrap().get_name().to_owned()).collect()
    };
    let (with, without) = (names(true), names(false));
    let mut v = Vec::new();
    if !with.is_empty() {
        v.push(format!("--with {}", with.join(",")));
    }
    if !without.is_empty() {
        v.push(format!("--without {}", without.join(",")));
    }
    v.join(" ")
}

/// Do one accepted item; keep going while it still has something to do (VSCodium just
/// installed: now its extensions). Err names a failed step.
fn apply_item(item: Item, home: &ShortshiftHome, facts: &mut Facts) -> Result<(), String> {
    let mut step = plan_item(item, facts);
    for _ in 0..2 {
        let Step::Offer { action, .. } = step else { break };
        println!("  {} {:<10} {}", mark_skip(), item.label(), dim("installing"));
        if !execute(&action, home)? {
            return Ok(()); // the user runs the printed command
        }
        record(home, &action);
        *facts = Facts::detect(home);
        step = plan_item(item, facts);
        if let Step::Offer { action: next, .. } = &step
            && *next == action
        {
            return Err("Setup ran the command, but could not confirm installation. Send the output above to your lab instructor.".into());
        }
    }
    show(item.label(), &step, false);
    Ok(())
}

/// Tab completion for bash and fish, in the folders those shells load by themselves
/// (bash-completion's per-user folder; fish's completions folder), written fresh each run so
/// they follow the launcher. No shell profile is edited; zsh and PowerShell: REFERENCE.md.
fn install_completions() {
    let Ok(me) = std::env::current_exe() else { return };
    let data = std::env::var_os("XDG_DATA_HOME").map_or_else(|| home_dir().join(".local/share"), PathBuf::from);
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home_dir().join(".config"), PathBuf::from);
    let mut done = Vec::new();
    for (shell, path) in [
        ("bash", data.join("bash-completion/completions/shortshift")),
        ("fish", config.join("fish/completions/shortshift.fish")),
    ] {
        // fish only where fish is (its folder or its command)
        if shell == "fish" && !config.join("fish").is_dir() && on_path("fish").is_none() {
            continue;
        }
        let Ok(out) = Command::new(&me).args(["completions", shell]).output() else { continue };
        if out.status.success()
            && path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(&path, &out.stdout).is_ok()
        {
            done.push(shell);
        }
    }
    if !done.is_empty() {
        println!("  {} {:<10} {}", mark_ok(), "completion", dim(&format!("Tab completes shortshift in {} (new shells)", done.join(" and "))));
    }
}

/// `setup --decide`: ask every question, print the answers as flags on stdout.
pub fn decide(home: &ShortshiftHome, opts: &Options) -> String {
    let facts = Facts::detect(home);
    eprintln!("  Vivado     {}", crate::vivado_discovery::status(facts.vivado.as_ref()));
    let mut prompt = Prompt::open(true);
    let plan = selection_plan(opts, &facts, &mut |item, q, d| {
        prompt.say(&format!("  {} {:<10} ", mark_skip(), item.label()));
        prompt.ask(q, d)
    });
    decide_line(&plan.requested)
}

/// Ask everything first, then do it, then print doctor's report. True when the machine
/// can build.
pub fn run(home: &ShortshiftHome, opts: &Options) -> Result<bool, String> {
    if !matches!(crate::doctor::platform(), "linux" | "macos" | "wsl") {
        return Err("setup is for Linux and macOS (on Windows, shortshift.exe's setup)".into());
    }
    if opts.decide {
        println!("{}", decide(home, opts));
        return Ok(true);
    }
    println!("{}\n", bold("shortshift setup"));
    let mut facts = Facts::detect(home);
    if let Some(found) = &facts.vivado {
        match crate::vivado_setup::record(&home.root, found) {
            Ok(crate::vivado_setup::Record::Written) => println!("  Recorded detected Vivado in modules/vivado/config.mk"),
            Ok(crate::vivado_setup::Record::ExistingConfig) => println!("  Kept existing modules/vivado/config.mk; verify its VIVADO_BIN if needed"),
            Ok(crate::vivado_setup::Record::NotUsable) => {},
            Err(e) => println!("  warning: {e}"),
        }
    } else {
        println!("  Vivado: get it from AMD (https://www.amd.com/en/products/software/adaptive-socs-and-fpgas/vivado.html), then rerun setup.\n  For a custom location, set VIVADO_BIN to the executable; shortshift never installs Vivado.");
    }
    show("docker", &docker_step(&facts), facts.docker.is_err());
    for item in ITEMS {
        if !matches!(plan_item(item, &facts), Step::Offer { .. }) {
            show(item.label(), &plan_item(item, &facts), false);
        }
    }
    let mut prompt = Prompt::open(false);
    let chosen = choose(opts, &facts, &mut |item, q, d| {
        prompt.say(&format!("  {} {:<10} ", mark_skip(), item.label()));
        prompt.ask(q, d)
    });
    if !chosen.is_empty() {
        println!();
    }
    let mut failed = Vec::new();
    for item in chosen {
        if let Err(e) = apply_item(item, home, &mut facts) {
            println!("    {} {e}", mark_bad());
            failed.push(item.label());
        }
    }
    install_completions();
    println!();
    let ready = crate::doctor::report_with(home, false);
    if !failed.is_empty() {
        println!("{} {} (above)", yellow("did not finish:"), failed.join(", "));
    }
    Ok(ready)
}

#[cfg(test)]
#[path = "tests/setup_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/setup_selection_tests.rs"]
mod selection_tests;
