//! `shortshift.exe` for Windows. Double-clicked (no arguments) or `shortshift setup`, it
//! prepares WSL2 + Docker + shortshift; with arguments it forwards them to `shortshift`
//! inside WSL, translating Windows paths. `shortshift flash` first attaches the board's
//! USB programmer to WSL with usbipd-win; so does the Linux launcher's `shortshift flash`
//! inside the distro, through this exe's hidden `attach-board` (setup records the exe's path
//! in the distro, `/etc/shortshift/windows-exe`). `shortshift update` replaces this exe and the
//! Linux launcher from the release and updates the toolchains; `shortshift uninstall` (or
//! `--uninstall`, or Settings > Apps) removes what setup made.
//!
//! Everything shortshift does runs inside WSL; this exe only sets that up and forwards.

#[macro_use]
mod report;
/// The editors and their settings, shared with `shortshift setup` on Linux and macOS.
#[path = "../../launcher_cli/src/editors.rs"]
#[allow(dead_code)] // shared with the launcher, which uses the rest
mod editors;
mod fetch;
mod gui;
mod lifecycle;
mod lsp_relay;
mod usb_tunnel;
mod plan;
mod wsl;
#[path = "../../launcher_cli/src/vivado_discovery.rs"]
#[allow(dead_code)] // the Linux search is the launcher's
mod vivado_discovery;
mod vivado;

use lifecycle::Extra;
use plan::{Choices, Editor, Fetch, Have, State, Task};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use report::Logged;

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

/// The Linux launcher, embedded by CI (empty in dev builds: setup downloads it then).
static LINUX_LAUNCHER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shortshift-linux"));
/// GitHub Releases root. `SHORTSHIFT_RELEASE_URL` still selects a mirror with the
/// historical `<base>/latest` and `<base>/vX.Y.Z` layout.
macro_rules! release_base {
    () => {
        "https://github.com/dsandall/shortshift_launcher/releases"
    };
}
const INSTALL_SH: &str = concat!(release_base!(), "/latest/download/install.sh");
/// The dedicated distribution setup imports (images/wsl/Dockerfile, exported by CI).
const DISTRO: &str = "shortshift";
const ROOTFS: &str = "shortshift-wsl-x86_64.tar.gz";
const ROOTFS_URL: &str = concat!(release_base!(), "/latest/download/shortshift-wsl-x86_64.tar.gz");
/// Inside the distro: wait up to 3 minutes for dockerd (systemd starts it on boot).
const WAIT_FOR_DOCKER: &str =
    "for i in $(seq 90); do docker info >/dev/null 2>&1 && exit 0; sleep 2; done; exit 1";

/// Setup with its outcome in the log too (the GUI otherwise shows it only in the window).
/// On the console it also waits for the extras still installing before it returns.
fn setup_logged() -> Result<bool, String> {
    let found = vivado::startup_detection();
    say!("Vivado: {}", vivado_discovery::status(found.as_ref()));
    let r = setup();
    if r.is_err() {
        stop_core();
    }
    if !report::gui() {
        let running = plan::still_running(&ROWS.lock().expect("rows").clone());
        if !running.is_empty() {
            let names: Vec<&str> = running.iter().map(|t| t.title()).collect();
            say!("\nWaiting for: {}", names.join(", "));
            wait_extras();
        }
    }
    match &r {
        Ok(true) => say!("\nsetup: restart Windows to continue"),
        Ok(false) => say!("\nsetup: finished"),
        Err(e) => say!("\nsetup stopped: {e}"),
    }
    r
}

/// The rows' states, shared by setup's core (its own thread) and the extras' threads.
static ROWS: Mutex<Vec<(Task, State)>> = Mutex::new(Vec::new());
static ROWS_CHANGED: Condvar = Condvar::new();
/// Set when the core stops on an error: rows it never reached count as failed for anyone
/// waiting on them.
static CORE_STOPPED: AtomicBool = AtomicBool::new(false);

fn row(t: Task, st: State) {
    row_titled(t, st, t.title());
}

fn row_titled(t: Task, st: State, title: &str) {
    if let Some(r) = ROWS.lock().expect("rows").iter_mut().find(|r| r.0 == t) {
        r.1 = st;
    }
    ROWS_CHANGED.notify_all();
    report::row(t, st, title);
}

fn stop_core() {
    CORE_STOPPED.store(true, Ordering::Relaxed);
    ROWS_CHANGED.notify_all();
}

/// Wait until `t` has finished (a row setup does not show counts as skipped).
fn wait_finished(t: Task) -> State {
    let mut g = ROWS.lock().expect("rows");
    loop {
        match g.iter().find(|r| r.0 == t) {
            None => return State::Skipped,
            Some(r) if r.1.finished() => return r.1,
            Some(_) if CORE_STOPPED.load(Ordering::Relaxed) => return State::Failed,
            Some(_) => g = ROWS_CHANGED.wait(g).expect("rows"),
        }
    }
}

fn wait_extras() {
    let mut g = ROWS.lock().expect("rows");
    while !plan::still_running(&g).is_empty() {
        g = ROWS_CHANGED.wait(g).expect("rows");
    }
}
/// What a forwarded command says before setup has run (after the `shortshift: ` prefix).
const NOT_SET_UP: &str = "not set up yet; run `shortshift setup`";
/// Digilent boards (Basys3) enumerate as an FTDI FT2232.
const PROGRAMMER: &str = "0403:6010";

struct Config {
    distro: String,
    user: String,
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(|| PathBuf::from("."), PathBuf::from);
    base.join("shortshift").join("wsl.txt")
}

fn load_config() -> Option<Config> {
    let text = std::fs::read_to_string(config_path()).ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    Some(Config { distro: get("distro")?, user: get("user")? })
}

fn save_config(c: &Config) -> Result<(), String> {
    let p = config_path();
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&p, format!("distro={}\nuser={}\n", c.distro, c.user))
        .map_err(|e| format!("cannot write {}: {e}", p.display()))
}

fn wsl_out(args: &[&str]) -> Option<(bool, String)> {
    wsl_out_within(args, 120)
}

/// `wsl.exe args` with its output, or None when it cannot run or does not finish within
/// `secs` (then it is killed: a wedged distro must not hang setup).
fn wsl_out_within(args: &[&str], secs: u64) -> Option<(bool, String)> {
    let mut child = match report::hidden(&mut Command::new("wsl.exe"))
        .args(args)
        .stdin(Stdio::null()) // see report::spawn_detached
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            say!("cannot run wsl.exe {}: {e}", args.join(" "));
            return None;
        }
    };
    let (mut out, mut err) = (child.stdout.take()?, child.stderr.take()?);
    let ro = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut b);
        b
    });
    let re = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut err, &mut b);
        b
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(200))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut text = wsl::decode_wsl_output(&ro.join().unwrap_or_default());
    text.push_str(&wsl::decode_wsl_output(&re.join().unwrap_or_default()));
    if status.is_none() {
        say!("wsl.exe {} did not finish within {secs} seconds and was stopped", args.join(" "));
    }
    status.map(|st| (st.success(), text))
}

/// Run `script` with sh inside `distro` (as root when `root`); output streams through.
// Scripts go through `--exec sh -c`: with plain `--`, wsl.exe joins the arguments into one
// line for the login shell to re-split, so `sh -c` would get only the script's first word.
fn wsl_sh(distro: &str, root: bool, script: &str) -> Result<(), String> {
    let mut c = Command::new("wsl.exe");
    c.args(["-d", distro]);
    if root {
        c.args(["-u", "root"]);
    }
    let st = c
        .args(["--exec", "sh", "-c", script])
        .status_logged()
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("`{script}` failed in the {distro} Linux system ({st})")) }
}

fn local_dir() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("shortshift"))
        .ok_or_else(|| "LOCALAPPDATA is not set".to_string())
}



/// Pipe `bytes` into `script` run by sh as `user` inside `distro`.
fn write_in_wsl(distro: &str, user: &str, script: &str, bytes: &[u8]) -> Result<(), String> {
    let mut c = report::hidden(&mut Command::new("wsl.exe"))
        .args(["-d", distro, "-u", user, "--exec", "sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::null()) // see report::spawn_detached
        .spawn()
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    c.stdin.take().unwrap().write_all(bytes).map_err(|e| e.to_string())?;
    let st = c.wait().map_err(|e| e.to_string())?;
    if st.success() { Ok(()) } else { Err(format!("`{script}` failed in the {distro} Linux system ({st})")) }
}

/// `setup --yes`: take every default, no final pause (scripted and test installs).
static ASSUME_YES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn assume_yes() -> bool {
    ASSUME_YES.load(std::sync::atomic::Ordering::Relaxed)
}

/// A yes/no question on the console (`shortshift setup`); `--yes` takes the default.
fn ask(q: &str, default_yes: bool) -> bool {
    if assume_yes() {
        say!("{q} [{}]", if default_yes { "yes" } else { "no" });
        return default_yes;
    }
    print!("{q} [{}] ", if default_yes { "Y/n" } else { "y/N" });
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    match line.trim().to_ascii_lowercase().as_str() {
        "" => default_yes,
        a => a.starts_with('y'),
    }
}

fn pause() {
    if assume_yes() || report::gui() {
        return;
    }
    print!("\nPress Enter to close this window.");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().lock().read_line(&mut String::new());
}

/// Run a program elevated (UAC prompt), wait for it, and return its exit code.
fn elevated_code(program: &str, args: &[&str]) -> Result<i32, String> {
    let list = wsl::ps_argument_list(args);
    let program_q = wsl::ps_quote(program);
    // Hidden: a console window of its own invites closing it, which kills the elevated
    // program mid-way (`wsl --install` then reports 0xc000013a).
    // Start-Process reports a declined (or timed-out) UAC prompt as an error and leaves $p
    // empty, so `exit $p.ExitCode` alone would exit 0: catch it and fail instead.
    let ps = format!(
        "try {{ $p = Start-Process -FilePath {program_q} -ArgumentList {list} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} \
         catch {{ Write-Output $_.Exception.Message; exit 1223 }}"
    );
    let st = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &ps])
        .status_logged()
        .map_err(|e| format!("cannot run powershell.exe: {e}"))?;
    match st.code() {
        Some(1223) => Err(format!(
            "the administrator prompt for {program} was declined or timed out; run setup again and choose Yes"
        )),
        Some(c) => Ok(c),
        None => Err(format!("{program} {} failed ({st})", args.join(" "))),
    }
}

/// Run a program elevated (UAC prompt) and wait for it.
fn elevated(program: &str, args: &[&str]) -> Result<(), String> {
    match elevated_code(program, args)? {
        0 => Ok(()),
        c => Err(format!("{program} {} failed (exit code {c})", args.join(" "))),
    }
}

/// Only one setup at a time: after a restart the resumed setup and a double-clicked one
/// would both import the distro and create the Linux user. The lock is the open file
/// itself (no sharing), so a crashed setup never leaves it held.
fn setup_lock() -> Result<std::fs::File, String> {
    let dir = local_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 0);
    o.open(dir.join("setup.lock")).map_err(|_| {
        "another setup is already running (setup starts on its own after a restart); \
         wait for it to finish"
            .to_string()
    })
}

/// Mark the restart as pending and run setup again after the next logon.
fn schedule_resume(pending: &std::path::Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(local_dir()?);
    let _ = std::fs::write(&pending, b"");
    // resume after the reboot, from the copy setup put in Programs (the downloaded file
    // may be deleted, or on a USB stick that is gone by then)
    let me = installed_exe()?;
    let _ = Command::new("reg.exe")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce",
            "/v",
            "shortshift-setup",
            "/d",
            &if report::gui() {
                format!("\"{}\" --resume", me.display())
            } else {
                format!("\"{}\" setup{}", me.display(), if assume_yes() { " --yes" } else { "" })
            },
            "/f",
        ])
        .status_logged();
    Ok(())
}

/// The image pins this exe's Linux launcher installs; setup downloads the default
/// toolchain's tarballs from them before the Linux system exists.
const IMAGES_TOML: &str = include_str!("../../../modules/images.toml");
/// usbipd-win, pinned: the release MSI from the project's GitHub, checked against its
/// SHA-256 before it runs. winget is only the fallback (managed PCs often lack or block it).
const USBIPD_MSI: &str = "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi";
const USBIPD_SHA256: &str = "1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938";
/// VS Code's current stable user installer; it runs only if Microsoft signed it.
const VSCODE_URL: &str = "https://update.code.visualstudio.com/latest/win32-x64-user/stable";
/// VSCodium, pinned: its user installer from the project's GitHub, checked by SHA-256 (the
/// release's own `.sha256`). Open Remote - WSL fetches the matching Linux server itself.
const CODIUM_URL: &str =
    "https://github.com/VSCodium/vscodium/releases/download/1.143.17232/VSCodiumUserSetup-x64-1.143.17232.exe";
const CODIUM_SHA256: &str = "969c878c06f823e1e48fbc4c8bc5f8b4e25a303c24bc28d1623a492560b5607e";
/// Surfer, pinned: its v0.7.0 Windows release from the project's GitLab, checked by SHA-256.
const SURFER_ZIP: &str =
    "https://gitlab.com/api/v4/projects/42073614/packages/generic/surfer/v0.7.0/surfer_win_v0.7.0.zip";
const SURFER_SHA256: &str = "4fbb0ad93e1aa958f6944c036a8d01b36b267a96e7f904683317235cd041fc24";
/// Where VS Code's settings point even-better-toml for shortshift.toml: the schema setup
/// writes into the Linux system, where the extension runs in a WSL window.
const SCHEMA_URI: &str = "file:///etc/shortshift/shortshift.schema.json";
const SCHEMA: &str = include_str!("../../launcher_cli/shortshift.schema.json");

/// Where setup keeps its downloads (they outlive a restart; removed once used).
fn downloads_dir() -> Result<PathBuf, String> {
    local_dir().map(|d| d.join("downloads"))
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
}

/// Where offline files (the rootfs, image tarballs) are: beside this exe, else, on the run that
/// resumes after WSL's restart (the installed copy, in another folder), where the first run
/// found them. Without this, files placed beside the downloaded exe were ignored whenever WSL
/// needed a restart.
fn beside_dir() -> Option<PathBuf> {
    let note = local_dir().ok()?.join("beside-dir");
    let has = |d: &std::path::Path| has_image_files(d) || d.join(ROOTFS).is_file();
    if let Some(d) = exe_dir().filter(|d| has(d)) {
        let _ = std::fs::write(&note, d.to_string_lossy().as_bytes());
        return Some(d);
    }
    if !gui::RESUME.load(Ordering::Relaxed) {
        return exe_dir();
    }
    std::fs::read_to_string(&note).ok().map(|s| PathBuf::from(s.trim())).filter(|d| has(d)).or_else(exe_dir)
}

/// Image tarballs in `d` (offline installs, pre-release tests, or setup's own downloads).
fn has_image_files(d: &std::path::Path) -> bool {
    std::fs::read_dir(d).is_ok_and(|mut it| {
        it.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".tar.zst")))
    })
}

fn distro_registered(distro: &str) -> bool {
    wsl_out(&["-l", "-q"])
        .map(|(_, t)| wsl::parse_distros(&t))
        .unwrap_or_default()
        .iter()
        .any(|d| d == distro)
}

/// Every download setup needs, started at once.
#[derive(Default)]
struct Downloads {
    usbipd: Option<Arc<fetch::Download>>,
    codium: Option<Arc<fetch::Download>>,
    vscode: Option<Arc<fetch::Download>>,
    surfer: Option<Arc<fetch::Download>>,
    rootfs: Option<Arc<fetch::Download>>,
    images: Vec<Arc<fetch::Download>>,
}

/// The Linux system's files (rootfs, images) are needed only after WSL is installed. On a
/// PC without WSL they start once its install is done: started at once, they share the
/// line with WSL's own download and the restart comes later (measured: 3:52 instead of
/// about 3:10 to the restart on a fresh Windows 11). A restart in between cuts them off;
/// the resumed setup continues them.
fn after_wsl() {
    wait_finished(Task::Wsl);
}

fn start_downloads(ch: &Choices, have: &Have, wsl_up: bool) -> Result<Downloads, String> {
    let dir = downloads_dir()?;
    let gate = |f: Fetch| -> Option<fn()> { (!wsl_up && f.waits_for_wsl()).then_some(after_wsl as fn()) };
    let tarballs = plan::default_tarballs(IMAGES_TOML);
    let mut d = Downloads::default();
    for f in plan::fetches(ch, have, tarballs.len()) {
        match f {
            Fetch::UsbipdMsi => {
                d.usbipd = Some(fetch::start(
                    "usbipd-win",
                    USBIPD_MSI,
                    dir.join("usbipd-win_5.3.0_x64.msi"),
                    fetch::Check::Sha256(USBIPD_SHA256.into()),
                    None,
                ))
            }
            Fetch::Editor(Editor::Codium) => {
                d.codium = Some(fetch::start(
                    "VSCodium",
                    CODIUM_URL,
                    dir.join("VSCodiumUserSetup-x64.exe"),
                    fetch::Check::Sha256(CODIUM_SHA256.into()),
                    None,
                ))
            }
            Fetch::Editor(Editor::VsCode) => {
                d.vscode = Some(fetch::start(
                    "Visual Studio Code",
                    VSCODE_URL,
                    dir.join("VSCodeUserSetup-x64.exe"),
                    fetch::Check::Later,
                    None,
                ))
            }
            Fetch::SurferZip => d.surfer = Some(start_surfer_download()?),
            Fetch::Rootfs => {
                d.rootfs = Some(fetch::start_after(
                    "the shortshift Linux system",
                    ROOTFS_URL,
                    dir.join(ROOTFS),
                    fetch::Check::ShaUrl(format!("{ROOTFS_URL}.sha256")),
                    None,
                    gate(f),
                ))
            }
            Fetch::Image(i) => {
                let t = &tarballs[i];
                d.images.push(fetch::start_after(
                    &t.file,
                    &format!("{}/{}", release_url(), t.file),
                    dir.join("images").join(&t.file),
                    fetch::Check::Sha256(t.sha256.clone()),
                    Some(t.size),
                    gate(f),
                ))
            }
        }
    }
    let all: Vec<Arc<fetch::Download>> =
        [&d.usbipd, &d.codium, &d.vscode, &d.surfer, &d.rootfs].into_iter().flatten().cloned().chain(d.images.iter().cloned()).collect();
    fetch::watch(all);
    Ok(d)
}

fn start_surfer_download() -> Result<Arc<fetch::Download>, String> {
    Ok(fetch::start(
        "Surfer",
        SURFER_ZIP,
        downloads_dir()?.join("surfer_win_v0.7.0.zip"),
        fetch::Check::Sha256(SURFER_SHA256.into()),
        None,
    ))
}

/// The options: the window's, the console's answers, or (resumed after the restart) the
/// ones written down before it.
fn gather_choices(pending: &std::path::Path) -> Result<Choices, String> {
    let file = local_dir()?.join("choices.txt");
    // the restart's own resume (RunOnce, `--resume`), or a console setup run again after it
    let resumed = pending.is_file() || gui::RESUME.load(Ordering::Relaxed);
    let c = if resumed && file.is_file() {
        Choices::parse(&std::fs::read_to_string(&file).unwrap_or_default())
    } else if report::gui() {
        gui::choices()
    } else {
        let usbipd = usbipd_installed() || ask("Install usbipd-win (connects the board's USB to Linux)?", true);
        let openxc7 = ask("Install the openxc7 toolchain (open source, the default)?", true);
        let opensstore = ask("Install opensstore too, for split-flow builds?", false);
        let codium = ask("Install the VSCodium editor?", true);
        // VS Code: asked with "yes" when it is on the PC already (setup adds the extensions)
        let vscode = ask("Install Visual Studio Code (or set up the one installed)?", editor_installed(Editor::VsCode));
        // Surfer, the standalone viewer, is an extra the window offers; the editor has Vaporview
        Choices { usbipd, opensstore, openxc7, codium, vscode, surfer: false }
    };
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let _ = std::fs::write(&file, c.format());
    say!("Options: {}", c.format().trim().replace('\n', ", "));
    Ok(c)
}

/// The extras, each on its own thread beside the core.
fn start_extras(ch: Choices, have: &Have, dl: &Downloads) {
    if ch.usbipd {
        let (msi, had) = (dl.usbipd.clone(), have.usbipd);
        std::thread::spawn(move || {
            row(Task::Usbipd, State::Running);
            let st = if had {
                say!("usbipd-win is installed.");
                State::Done
            } else {
                install_usbipd(msi)
            };
            row(Task::Usbipd, st);
        });
    }
    let editors = ch.editors();
    if !editors.is_empty() {
        let exes = (dl.codium.clone(), dl.vscode.clone());
        std::thread::spawn(move || {
            let names = editors.iter().map(|e| e.name()).collect::<Vec<_>>().join(", ");
            row_titled(Task::Editor, State::Running, &names);
            // one after the other: each editor's own installer, extensions and settings
            let mut st = State::Done;
            for e in editors {
                let exe = match e {
                    Editor::Codium => exes.0.clone(),
                    Editor::VsCode => exes.1.clone(),
                };
                if install_editor(e, exe) != State::Done {
                    st = State::Failed;
                }
            }
            row_titled(Task::Editor, st, &names);
        });
    }
    if ch.surfer {
        let zip = dl.surfer.clone();
        std::thread::spawn(move || {
            row(Task::Surfer, State::Running);
            if let Some(t) = Task::Surfer.waits_for(&ch) {
                wait_finished(t);
            }
            let st = install_surfer(zip);
            row(Task::Surfer, st);
        });
    }
}

/// WSL's install, elevated. With usbipd-win's MSI already downloaded and checked, it goes
/// in the same elevated run: one administrator prompt for both, one MSI after the other.
fn install_wsl(dl: &Downloads) -> Result<(), String> {
    let msi = dl
        .usbipd
        .as_ref()
        .filter(|_| !usbipd_installed())
        .and_then(|d| d.wait_for(std::time::Duration::from_secs(60)))
        .and_then(Result::ok);
    let Some(msi) = msi else {
        return elevated("wsl.exe", &["--install", "--no-distribution"]);
    };
    let script = local_dir()?.join("install-wsl.ps1");
    std::fs::write(&script, INSTALL_WSL_PS1).map_err(|e| format!("cannot write {}: {e}", script.display()))?;
    let (script_s, msi_s) = (script.display().to_string(), msi.display().to_string());
    let code = elevated_code(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script_s, "-Msi", &msi_s],
    )?;
    let _ = std::fs::remove_file(&script);
    match code {
        0 => Ok(()),
        c => Err(format!("wsl.exe --install --no-distribution failed (exit code {c})")),
    }
}

/// Run elevated by [`install_wsl`]: WSL, then usbipd-win's MSI. Exits with WSL's code;
/// usbipd-win's own row checks for it afterwards.
const INSTALL_WSL_PS1: &str = r#"param([string]$Msi)
& "$env:SystemRoot\System32\wsl.exe" --install --no-distribution
$w = $LASTEXITCODE
if ($Msi) { Start-Process -FilePath msiexec.exe -ArgumentList @('/i', ('"' + $Msi + '"'), '/qn', '/norestart') -Wait | Out-Null }
exit $w
"#;

/// `shortshift list` in the Linux system names `tc` (installed already).
fn toolchain_listed(distro: &str, user: &str, tc: &str) -> bool {
    wsl_out(&["-d", distro, "-u", user, "--exec", "/usr/local/bin/shortshift", "list"])
        .filter(|(ok, _)| *ok)
        .is_some_and(|(_, t)| t.lines().any(|l| l.starts_with(tc)))
}

/// Ok(true) when Windows must restart (WSL was just installed) before setup can continue.
/// Returns once the core is done; the extras may still be installing (see `setup_logged`).
fn setup() -> Result<bool, String> {
    say!("shortshift setup: WSL, a Linux system for shortshift with Docker, and the toolchain");
    let _lock = setup_lock()?;
    let pending = local_dir()?.join("wsl-install-pending");
    let ch = gather_choices(&pending)?;
    let tasks = ch.tasks();
    CORE_STOPPED.store(false, Ordering::Relaxed);
    *ROWS.lock().expect("rows") = tasks.iter().map(|t| (*t, State::Pending)).collect();
    report::plan(tasks);

    skip_wsl_welcome();
    // what is here already, so nothing is fetched twice; then every download at once
    let wsl_up = wsl_out(&["--status"]).is_some_and(|(ok, _)| ok);
    let here = beside_dir();
    let images_beside = here.as_ref().is_some_and(|d| has_image_files(d));
    let rootfs_beside = here.as_ref().map(|d| d.join(ROOTFS)).filter(|p| p.is_file());
    let have = Have {
        usbipd: usbipd_installed(),
        codium: editor_installed(Editor::Codium),
        vscode: editor_installed(Editor::VsCode),
        distro: wsl_up && distro_registered(DISTRO),
        rootfs_beside: rootfs_beside.is_some(),
        images_beside,
    };
    let dl = start_downloads(&ch, &have, wsl_up)?;
    start_extras(ch, &have, &dl);

    row(Task::Command, State::Running);
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if installed_by_winget(&me) {
        say!("winget installed shortshift and keeps it on the PATH.");
    } else {
        add_self_to_path(&me)?;
    }
    row(Task::Command, State::Done);

    row(Task::Wsl, State::Running);
    let mut wsl_ok = wsl_up;
    if !wsl_ok && pending.is_file() {
        // WSL was installed before the restart; it finishes setting itself up after logon,
        // and until then `wsl --status` fails. Wait for it instead of installing again.
        say!("Waiting for WSL to finish setting up after the restart (up to 5 minutes) ...");
        for i in 0..60 {
            std::thread::sleep(std::time::Duration::from_secs(5));
            match wsl_out(&["--status"]) {
                Some((true, _)) => {
                    wsl_ok = true;
                    break;
                }
                // what WSL says while it is not ready, once a minute
                Some((false, t)) if i % 12 == 0 => say!("wsl --status: {}", t.trim()),
                _ => {}
            }
        }
    }
    if !wsl_ok {
        say!("WSL is not installed. Installing it needs administrator approval and a restart.");
        if !report::gui() && !ask("Install WSL now?", true) {
            return Err("shortshift needs WSL; run setup again to install it".into());
        }
        install_wsl(&dl)?;
        schedule_resume(&pending)?;
        row_titled(Task::Wsl, State::Done, "WSL (Windows Subsystem for Linux): restart to finish");
        say!("\nWSL is installed. Restart Windows; setup continues on its own after you sign in.");
        return Ok(true);
    }
    let _ = std::fs::remove_file(&pending);
    say!("WSL is installed.");
    row(Task::Wsl, State::Done);

    row(Task::Distro, State::Running);
    let distro = DISTRO.to_string();
    let user = wsl::linux_user(&std::env::var("USERNAME").unwrap_or_else(|_| "user".into()));
    if distro_registered(&distro) {
        say!("The shortshift Linux system is already installed.");
    } else {
        let rootfs = match (&rootfs_beside, &dl.rootfs) {
            (Some(p), _) => p.clone(),
            (None, Some(d)) => d.wait().map_err(|e| {
                format!(
                    "{e}; check the internet connection and run setup again \
                     (without internet: put {ROOTFS} next to shortshift.exe)"
                )
            })?,
            (None, None) => return Err(format!("{ROOTFS} was not downloaded; run setup again")),
        };
        let dir = local_dir()?.join("wsl");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        say!("Creating the shortshift Linux system from {} ...", rootfs.display());
        let (dir_s, rootfs_s) = (dir.display().to_string(), rootfs.display().to_string());
        let args = ["--import", distro.as_str(), &dir_s, &rootfs_s, "--version", "2"];
        say!("$ wsl.exe {}", args.join(" "));
        let (ok, out) = wsl_out_within(&args, 900)
            .ok_or("creating the shortshift Linux system did not finish within 15 minutes; restart Windows and run setup again")?;
        if !out.trim().is_empty() {
            say!("{}", out.trim_end());
        }
        if !ok {
            // WSL is present but Windows has not restarted since it was installed (or an
            // install was cut short): the virtual machine platform is not running yet.
            if wsl::needs_restart(&out) {
                // Re-running the install is harmless on a complete WSL and enables whatever
                // a cut-short one left out, so no state needs a manual repair or a rollback.
                say!("WSL is not ready: its install was interrupted, or Windows has not restarted since. Running the WSL install again ...");
                elevated("wsl.exe", &["--install", "--no-distribution"])?;
                schedule_resume(&pending)?;
                row(Task::Distro, State::Pending);
                say!("\nRestart Windows to finish installing WSL; setup continues on its own after you sign in.");
                return Ok(true);
            }
            return Err("cannot create the shortshift Linux system: wsl --import failed (its output is above)".into());
        }
        // the import copied it; a downloaded rootfs is not needed again
        if rootfs_beside.is_none() {
            let _ = std::fs::remove_file(&rootfs);
        }
    }
    row(Task::Distro, State::Done);

    row_titled(Task::User, State::Running, &format!("Linux user '{user}'"));
    wsl_sh(
        &distro,
        true,
        &format!(
            "id -u {user} >/dev/null 2>&1 || useradd -m -s /bin/bash -G sudo,docker,plugdev {user}; \
             usermod -aG docker,plugdev {user}"
        ),
    )?;
    let current = wsl_out(&["-d", &distro, "-u", "root", "--", "cat", "/etc/wsl.conf"])
        .filter(|(ok, _)| *ok)
        .map(|(_, t)| t)
        .unwrap_or_default();
    let (conf, changed) = wsl::wsl_conf(&current, &user);
    if changed {
        write_in_wsl(&distro, "root", "cat > /etc/wsl.conf", conf.as_bytes())?;
    }
    // Linux systems from 0.1.0-0.1.3 lack pam_systemd: logins never got a systemd session,
    // so every WSL start waited about a minute and printed "Failed to start the systemd
    // user session". The image has it now; add it to older ones (needs the network; a
    // failure leaves the slow start, not a broken system).
    if wsl_sh(&distro, true, DISTRO_REPAIR).is_err() {
        say!("note: cannot add pam_systemd to the Linux system; WSL may take a minute to start");
    }
    // restart the distro so systemd, the default user and the docker group take effect
    let _ = Command::new("wsl.exe").args(["--terminate", &distro]).status_logged();
    save_config(&Config { distro: distro.clone(), user: user.clone() })?;
    row_titled(Task::User, State::Done, &format!("Linux user '{user}'"));

    row(Task::Launcher, State::Running);
    install_launcher(&distro)?;
    row(Task::Launcher, State::Done);

    row(Task::Docker, State::Running);
    // One wsl session for the whole wait: each separate `wsl.exe` probe boots the distro,
    // fails before dockerd listens, and WSL shuts the idle distro down again, so separate
    // probes never see Docker up.
    let up = wsl_out_within(&["-d", &distro, "-u", &user, "--exec", "sh", "-c", WAIT_FOR_DOCKER], 240)
        .is_some_and(|(ok, _)| ok);
    if !up {
        say!("Docker did not start within 3 minutes. Diagnostics:");
        for diag in [
            "systemctl is-system-running",
            "systemctl --failed --no-pager",
            "systemctl status docker.service --no-pager -n 0",
            "journalctl -b -u docker.service --no-pager -n 40",
        ] {
            say!("$ {diag}");
            if let Some((_, t)) = wsl_out_within(&["-d", &distro, "-u", "root", "--exec", "sh", "-c", diag], 30) {
                say!("{}", t.trim_end());
            }
        }
        return Err(format!(
            "Docker did not start in the {distro} Linux system; run `wsl --shutdown` in a terminal, \
             then run setup again (diagnostics: {})",
            report::log_path().display()
        ));
    }
    say!("Docker is running.");
    row(Task::Docker, State::Done);

    row(Task::Toolchain, State::Running);
    // already installed (setup run again, e.g. a newer shortshift.exe): bring it in line with
    // this version's pins instead
    let have_toolchain = wsl_out(&["-d", &distro, "-u", &user, "--exec", "/usr/local/bin/shortshift", "list"])
        .filter(|(ok, _)| *ok)
        .is_some_and(|(_, t)| t.lines().any(|l| l.starts_with("opensstore") || l.starts_with("openxc7")));
    let wanted = ch.toolchains();
    let mut toolchain = have_toolchain || !wanted.is_empty();
    if toolchain {
        // image files beside shortshift.exe (offline installs, pre-release tests) and the
        // ones setup downloaded go to the launcher's image cache, so install uses them
        // instead of downloading (it checks each file's SHA-256 again)
        let fetched = downloads_dir()?.join("images");
        let got = dl.images.iter().filter(|d| d.wait().is_ok()).count();
        let dirs: Vec<PathBuf> = here
            .iter()
            .filter(|_| images_beside)
            .cloned()
            .chain((got > 0).then(|| fetched.clone()))
            .collect();
        for d in &dirs {
            say!("Copying the image files in {} into the shortshift Linux system ...", d.display());
            let _ = Command::new("wsl.exe")
                .args(["-d", &distro, "-u", &user, "--exec", "sh", "-c",
                       "d=$(wslpath -u \"$1\") && mkdir -p ~/.shortshift/image-cache && cp \"$d\"/*.tar.zst ~/.shortshift/image-cache/",
                       "sh"])
                .arg(d.display().to_string())
                .status_logged();
        }
        let ss = |args: &[&str]| {
            Command::new("wsl.exe")
                .args(["-d", &distro, "-u", &user, "--exec", "/usr/local/bin/shortshift"])
                .args(args)
                .status_logged()
                .map_err(|e| format!("cannot run wsl.exe: {e}"))
        };
        if have_toolchain {
            say!("Updating the installed toolchains for this launcher version (`shortshift update`) ...");
            if !ss(&["update", "--repin-only"])?.success() {
                say!("warning: the toolchains were not updated (they still work as they were); run `shortshift update` in a new terminal");
            }
        }
        // each chosen toolchain not there yet; the rest of setup is usable without one, and a
        // failed download is retried by hand
        let mut installed = Vec::new();
        for tc in &wanted {
            if have_toolchain && toolchain_listed(&distro, &user, tc) {
                installed.push(*tc);
                continue;
            }
            if ss(&["install", tc])?.success() {
                installed.push(*tc);
            } else {
                say!("warning: {tc} is not installed; run `shortshift install {tc}` in a new terminal");
            }
        }
        // the default: the first chosen toolchain, on a fresh install only (a rerun keeps the
        // student's own default)
        if !have_toolchain {
            if let Some(first) = wanted.iter().find(|t| installed.contains(t)) {
                let _ = ss(&["default", first]);
            }
        }
        toolchain = have_toolchain || !installed.is_empty();
        if installed.len() == wanted.len() {
            let _ = std::fs::remove_dir_all(&fetched);
        }
    }
    // the examples in the WSL home (fast disk), so there is something to build right away
    say!("Copying the examples to ~/ss-examples in the Linux system ...");
    let _ = Command::new("wsl.exe")
        .args(["-d", &distro, "-u", &user, "--exec", "sh", "-c",
               "test -d ~/ss-examples || /usr/local/bin/shortshift examples ~/ss-examples >/dev/null"])
        .status_logged();
    add_terminal_shortcut(&distro, &user);

    say!("\nChecking the installation:\n");
    let _ = Command::new("wsl.exe")
        .args(["-d", &distro, "-u", &user, "--exec", "/usr/local/bin/shortshift", "doctor"])
        .status_logged();
    row(Task::Toolchain, if toolchain { State::Done } else { State::Skipped });
    let install = if toolchain { "" } else { "\x20 shortshift install openxc7\n" };
    let next = format!(
        "\nDone. Open the shortshift terminal: press the Windows key, type shortshift, press Enter.\n\
         It opens in ~/ss-examples in the Linux system. There, run:\n\
         {install}\
         \x20 cd ~/ss-examples/rca\n\
         \x20 shortshift sim\n\
         \x20 shortshift build\n\
         \x20 shortshift flash\n\
         From PowerShell instead: run `wsl -d {distro}` first, then `cd ~/ss-examples/rca`.\n\
         The first `shortshift flash` asks for administrator approval to share the board's USB with Linux.\n\
         Keep projects in the Linux system (\\\\wsl$\\{distro}\\home\\{user}): builds there are much faster than on C:\\.\n\
         Open a project in the editor: run `codium .` in its folder (`code .` for Visual Studio Code)."
    );
    // the window shows the next steps in its done card; the log keeps them too
    if report::gui() { report::log_only(&next) } else { say!("{next}") }
    Ok(false)
}

/// WSL shows its own welcome window the first time it starts, on top of the installer;
/// mark it as seen (WSL sets the same value once it has shown it).
fn skip_wsl_welcome() {
    let _ = report::hidden(&mut Command::new("reg.exe"))
        .args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss", "/v", "OOBEComplete", "/t", "REG_DWORD", "/d", "1", "/f"])
        .stdin(Stdio::null())
        .output();
}

/// The Start menu's "shortshift": a terminal in the Linux system, in ~/ss-examples. One
/// thing to click for a student who has never opened a terminal. Optional: a warning.
fn add_terminal_shortcut(distro: &str, user: &str) {
    let Some(lnk) = terminal_shortcut() else { return };
    let wsl = std::env::var("SystemRoot").map_or_else(|_| r"C:\Windows".into(), |r| r) + r"\System32\wsl.exe";
    let icon = installed_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| wsl.clone());
    let ps = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut({lnk}); $s.TargetPath = {wsl}; \
         $s.Arguments = {args}; $s.IconLocation = {icon}; $s.Description = 'A terminal in the shortshift Linux system'; $s.Save()",
        lnk = wsl::ps_quote(&lnk.display().to_string()),
        wsl = wsl::ps_quote(&wsl),
        args = wsl::ps_quote(&format!("-d {distro} --cd /home/{user}/ss-examples")),
        icon = wsl::ps_quote(&format!("{icon},0")),
    );
    let ok = report::hidden(&mut Command::new("powershell.exe"))
        .args(["-NoProfile", "-Command", &ps])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());
    if ok {
        say!("Added shortshift to the Start menu: it opens a terminal in the Linux system.");
    } else {
        say!("warning: cannot add shortshift to the Start menu; open a terminal and run `wsl -d {distro}` instead");
    }
}

/// The Start menu shortcut's file (per user).
fn terminal_shortcut() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs\shortshift.lnk"))
}

/// The installer's "Open the shortshift terminal" button: what the Start menu entry opens.
fn open_terminal_gui() -> Result<(), String> {
    let lnk = terminal_shortcut().filter(|p| p.is_file()).ok_or("the Start menu entry is missing; run setup again")?;
    let mut e = Command::new("explorer.exe");
    e.arg(lnk);
    report::spawn_detached(e);
    Ok(())
}

/// The installer's "Open the examples" button: copy them into the WSL home (logged), then
/// show the folder in Explorer.
fn open_examples_gui() -> Result<(), String> {
    let c = load_config().ok_or("setup has not finished; run it again")?;
    let dest = format!("/home/{}/ss-examples", c.user);
    let st = Command::new("wsl.exe")
        .args(["-d", &c.distro, "-u", &c.user, "--exec", "/usr/local/bin/shortshift", "examples", &dest])
        .status_logged()
        .map_err(|e| e.to_string())?;
    if !st.success() && !std::path::Path::new(&format!(r"\\wsl$\{}{}", c.distro, dest.replace('/', "\\"))).exists() {
        return Err(format!("shortshift examples failed ({st})"));
    }
    let mut e = Command::new("explorer.exe");
    e.arg(format!(r"\\wsl$\{}\home\{}\ss-examples", c.distro, c.user));
    report::spawn_detached(e);
    Ok(())
}


/// Download `url` to `dest` with Windows' own curl.exe.
fn download(url: &str, dest: &std::path::Path) -> Result<(), String> {
    let st = Command::new("curl.exe")
        .args(["-fsSL", "--retry", "3", "-o"])
        .arg(dest)
        .arg(url)
        .status_logged()
        .map_err(|e| format!("cannot run curl.exe: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("cannot download {url} ({st})")) }
}

/// One PowerShell expression's output, trimmed (hidden, not logged).
fn ps_value(expr: &str) -> Option<String> {
    let o = report::hidden(&mut Command::new("powershell.exe"))
        .args(["-NoProfile", "-Command", expr])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// usbipd-win, after WSL (one MSI install at a time; WSL's install may have brought it in
/// already, in the same administrator prompt). Optional: flashing is the only thing that
/// needs it, and `shortshift flash` says how to get it.
fn install_usbipd(msi: Option<Arc<fetch::Download>>) -> State {
    wait_finished(Task::Wsl);
    let done = |msi: &Option<Arc<fetch::Download>>| {
        if let Some(p) = msi.as_ref().and_then(|d| d.wait().ok()) {
            let _ = std::fs::remove_file(p);
        }
    };
    if usbipd_installed() {
        say!("usbipd-win is installed.");
        record_installed(Extra::Usbipd);
        done(&msi);
        return State::Done;
    }
    let pinned = msi.as_ref().ok_or("not downloaded".to_string()).and_then(|d| d.wait());
    let r = match pinned {
        Ok(p) => match elevated_code("msiexec.exe", &["/i", &p.display().to_string(), "/qn", "/norestart"]) {
            // 3010 and 1641: installed, a restart finishes it
            Ok(0 | 3010 | 1641) => Ok(()),
            Ok(c) => Err(format!("its installer failed (exit code {c})")),
            Err(e) => Err(e),
        },
        Err(e) => {
            say!("{e}; trying winget instead");
            let st = Command::new("winget.exe")
                .args([
                    "install", "--exact", "--id", "dorssel.usbipd-win",
                    "--accept-source-agreements", "--accept-package-agreements",
                ])
                .status_logged();
            if st.is_ok_and(|s| s.success()) { Ok(()) } else { Err("winget could not install it".into()) }
        }
    };
    done(&msi);
    match r {
        Ok(()) => {
            record_installed(Extra::Usbipd);
            State::Done
        }
        Err(e) => {
            say!("warning: usbipd-win is not installed ({e}), so flashing will not work; run setup again later, or install it from https://github.com/dorssel/usbipd-win/releases");
            State::Failed
        }
    }
}


/// An editor's user install folder (no administrator rights).
fn editor_dir(e: Editor) -> Option<PathBuf> {
    let folder = match e {
        Editor::VsCode => "Microsoft VS Code",
        Editor::Codium => "VSCodium",
    };
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join(folder))
}

/// An editor's command-line launcher (`bin\code.cmd`, `bin\codium.cmd`): the user
/// install, else the system-wide one.
fn editor_cli(e: Editor) -> Option<PathBuf> {
    let (folder, cmd) = match e {
        Editor::VsCode => ("Microsoft VS Code", "code.cmd"),
        Editor::Codium => ("VSCodium", "codium.cmd"),
    };
    let system = PathBuf::from(r"C:\Program Files").join(folder);
    [editor_dir(e), Some(system)].into_iter().flatten().map(|d| d.join("bin").join(cmd)).find(|p| p.is_file())
}

fn editor_installed(e: Editor) -> bool {
    editor_cli(e).is_some()
}

/// `<editor> --install-extension` for each of `ids`, in one run.
fn editor_install_extensions(e: Editor, ids: &[&str]) -> bool {
    let Some(cli) = editor_cli(e) else { return false };
    // the extensions slang replaces go first: slang refuses to run beside Verilog-HDL
    for id in Editor::RETIRED_EXTENSIONS {
        // one run each: an extension that is not installed fails its own run only
        let _ = Command::new("cmd.exe").arg("/c").arg(&cli).args(["--uninstall-extension", id])
            .env("NODE_OPTIONS", "--no-deprecation").output();
    }
    let mut c = Command::new("cmd.exe");
    c.arg("/c").arg(&cli);
    for id in ids {
        c.args(["--install-extension", id]);
    }
    // the editors' CLI prints a Node deprecation warning otherwise
    c.env("NODE_OPTIONS", "--no-deprecation").status_logged().is_ok_and(|s| s.success())
}

/// The editor (its installer, when it is not there yet: VS Code only if Microsoft signed
/// it, VSCodium only with its pinned SHA-256), its WSL extension, the language extensions,
/// and the settings that make them work in a WSL window without a click. Optional: the
/// core never waits for it.
fn install_editor(e: Editor, exe: Option<Arc<fetch::Download>>) -> State {
    if !editor_installed(e) {
        let r = (|| {
            let exe = exe.ok_or("not downloaded")?.wait()?;
            let signed = match e {
                Editor::Codium => Ok(()), // checked by its SHA-256 when downloaded
                Editor::VsCode => {
                    let sig = ps_value(&format!(
                        "$s = Get-AuthenticodeSignature {}; \"$($s.Status)|$($s.SignerCertificate.Subject)\"",
                        wsl::ps_quote(&exe.display().to_string())
                    ))
                    .unwrap_or_default();
                    if sig.starts_with("Valid|") && sig.contains("O=Microsoft Corporation") {
                        Ok(())
                    } else {
                        Err(format!("the VS Code installer is not signed by Microsoft ({sig})"))
                    }
                }
            };
            let r = signed.and_then(|()| {
                Command::new(&exe)
                    .args(["/VERYSILENT", "/NORESTART", "/MERGETASKS=!runcode,addcontextmenufiles,addcontextmenufolders,addtopath"])
                    .status_logged()
                    .map_err(|err| format!("cannot run the {} installer: {err}", e.name()))
                    .and_then(|st| if st.success() { Ok(()) } else { Err(format!("the {} installer failed ({st})", e.name())) })
            });
            let _ = std::fs::remove_file(&exe);
            r
        })();
        if let Err(err) = r {
            let site = match e {
                Editor::VsCode => "https://code.visualstudio.com",
                Editor::Codium => "https://vscodium.com",
            };
            say!("warning: {} is not installed ({err}); install it from {site}", e.name());
            return State::Failed;
        }
        record_installed(match e {
            Editor::VsCode => Extra::Vscode,
            Editor::Codium => Extra::Codium,
        });
    } else {
        say!("{} is installed.", e.name());
    }
    let mut ids: Vec<&str> = e.wsl_extension().into_iter().collect();
    ids.extend(e.extensions()); // Vaporview too: VSCodium opens WSL folders from Windows, so waveforms need it here
    let ok = editor_install_extensions(e, &ids);
    write_editor_settings(e);
    if ok {
        State::Done
    } else {
        say!("warning: {}'s extensions did not all install; install {} from its Extensions view", e.name(), ids.join(", "));
        State::Failed
    }
}

/// An editor's user settings.json.
fn editor_settings_path(e: Editor) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(e.config_dir_name()).join(r"User\settings.json"))
}

/// The shortshift.toml schema, where the editor's TOML extension runs: inside the Linux
/// system for VS Code (a WSL window), on Windows for VSCodium. A `\\wsl.localhost` file
/// URI does not work there (the extension reads it as a relative path), so VSCodium's
/// copy goes to %LOCALAPPDATA%\shortshift.
fn schema_uri(e: Editor) -> String {
    match e {
        Editor::VsCode => SCHEMA_URI.to_string(),
        Editor::Codium => {
            let Ok(p) = local_dir().map(|d| d.join("shortshift.schema.json")) else { return SCHEMA_URI.to_string() };
            if let Err(err) = std::fs::write(&p, SCHEMA) {
                say!("warning: cannot write {}: {err}", p.display());
            }
            format!("file:///{}", p.display().to_string().replace('\\', "/"))
        }
    }
}

/// The settings both editors get ([`plan::editor_settings`]); the student's own values stay.
fn write_editor_settings(e: Editor) {
    let Some(p) = editor_settings_path(e) else { return };
    // User tasks belong to the Windows client, including VS Code's WSL windows.
    // VSCodium runs shell tasks through its WSL terminal profile below.
    write_editor_tasks(&p.with_file_name("tasks.json"));
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let mut want = plan::editor_settings(e, &schema_uri(e));
    if e == Editor::VsCode {
        // VS Code's WSL window runs the Linux launcher; a full path does not depend on PATH
        want.retain(|(k, _)| *k != "slang.path");
        want.push(("slang.path", "\"/usr/local/bin/shortshift\"".to_string()));
    }
    if e == Editor::Codium {
        hide_codium_activity_items(&p);
        want.extend(plan::wsl_terminal_settings(plan::DISTRO));
        // VSCodium runs on Windows: its language server is this exe's relay into the
        // Linux system (VS Code's WSL window runs the Linux `shortshift` directly)
        if let Ok(exe) = installed_exe() {
            want.retain(|(k, _)| *k != "slang.path");
            want.push(("slang.path", serde_json::to_string(&exe.display().to_string()).unwrap_or_default()));
        }
    }
    match plan::settings_with(&old, &want) {
        Some(new) => {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            match std::fs::write(&p, new) {
                Ok(()) => say!("Wrote {}'s settings: extensions work in the Linux system without a prompt; no welcome page or tips.", e.name()),
                Err(err) => say!("warning: cannot write {}: {err}", p.display()),
            }
        }
        None if old.trim().is_empty() || old.trim_start().starts_with('{') => {}
        None => say!("warning: {} is not a plain settings object; setup left it alone", p.display()),
    }
}

/// Run and Debug and Accounts out of VSCodium's activity bar, only while it is closed.
fn hide_codium_activity_items(settings: &std::path::Path) {
    let running = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq VSCodium.exe", "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("VSCodium.exe"));
    if running {
        say!("VSCodium is open, so Run and Debug and Accounts stay in its side bar; quit it and run setup again to hide them.");
        return;
    }
    match editors::hide_activity_items(settings.parent().unwrap()) {
        Ok(()) => say!("VSCodium: Run and Debug and Accounts hidden from the side bar."),
        Err(err) => say!("warning: cannot hide Run and Debug and Accounts ({err})"),
    }
}

fn write_editor_tasks(p: &std::path::Path) {
    let result = (|| -> std::io::Result<()> {
        let old = match std::fs::read_to_string(p) {
            Ok(s) => s,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(err),
        };
        if let Some(new) = plan::tasks_with(&old) {
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(p, new)?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        say!("warning: cannot write {} ({err}); run the installer again to retry", p.display());
    }
}

/// Surfer, the standalone waveform viewer app (an extra; the editor's viewer is Vaporview),
/// in %LOCALAPPDATA%\Programs\Surfer with a Start menu entry. Optional: never fails setup.
fn install_surfer(zip: Option<Arc<fetch::Download>>) -> State {
    let r = (|| {
        let local = local_dir()?;
        let zip = match zip {
            Some(d) => d,
            None => start_surfer_download()?,
        }
        .wait()?;
        let dir = local.parent().ok_or("no LOCALAPPDATA")?.join("Programs").join("Surfer");
        let ps = format!(
            "Expand-Archive -Force -Path {zip} -DestinationPath {dir}; \
             $l = Join-Path ([Environment]::GetFolderPath('Programs')) 'Surfer.lnk'; \
             $s = (New-Object -ComObject WScript.Shell).CreateShortcut($l); \
             $s.TargetPath = {exe}; $s.Save()",
            zip = wsl::ps_quote(&zip.display().to_string()),
            dir = wsl::ps_quote(&dir.display().to_string()),
            exe = wsl::ps_quote(&dir.join("surfer.exe").display().to_string())
        );
        let st = report::hidden(&mut Command::new("powershell.exe"))
            .args(["-NoProfile", "-Command", &ps])
            .status_logged()
            .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&zip);
        if st.success() { Ok(dir) } else { Err(format!("cannot unpack Surfer ({st})")) }
    })();
    match r {
        Ok(dir) => {
            say!("Surfer is installed in {} (Start menu: Surfer).", dir.display());
            record_installed(Extra::SurferApp);
            State::Done
        }
        Err(e) => {
            say!("warning: Surfer is not installed ({e}); get it from https://surfer-project.org");
            State::Failed
        }
    }
}

/// Where setup puts the exe (and `ss.exe`) on the user PATH.
fn programs_dir() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Programs").join("shortshift"))
        .ok_or_else(|| "LOCALAPPDATA is not set".to_string())
}

/// Copy `src` over `dst`, which may be a running exe (`shortshift update` runs from it):
/// Windows refuses to overwrite one but lets it be renamed aside; a later run deletes it.
fn replace_file(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    match std::fs::copy(src, dst) {
        Ok(_) => Ok(()),
        Err(_) if dst.exists() => {
            let name = dst.file_name().unwrap_or_default().to_string_lossy();
            let aside = dst.with_file_name(format!("{name}.old-{}", std::process::id()));
            std::fs::rename(dst, &aside)?;
            std::fs::copy(src, dst).map(|_| ())
        }
        Err(e) => Err(e),
    }
}

/// What setup itself installed (`installed.txt`), so uninstall offers only those.
fn record_path() -> Result<PathBuf, String> {
    local_dir().map(|d| d.join("installed.txt"))
}

fn record_installed(e: Extra) {
    let Ok(p) = record_path() else { return };
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let _ = std::fs::write(&p, lifecycle::record_with(&old, e));
}

/// Apps & Features' entry (HKCU: no administrator rights): its Uninstall runs this exe's
/// `uninstall`.
fn register_uninstall(dir: &std::path::Path) {
    for (name, kind, data) in lifecycle::uninstall_values(&dir.display().to_string(), lifecycle::VERSION) {
        let _ = report::hidden(&mut Command::new("reg.exe"))
            .args(["add", lifecycle::UNINSTALL_KEY, "/v", name, "/t", kind, "/d", &data, "/f"])
            .stdin(Stdio::null())
            .output();
    }
}

/// Copy this exe to %LOCALAPPDATA%\Programs\shortshift and put that on the user PATH.
fn add_self_to_path(me: &std::path::Path) -> Result<(), String> {
    let dir = programs_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // exes an earlier update renamed aside while they ran
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if lifecycle::is_left_over(&e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let target = dir.join("shortshift.exe");
    if me != target.as_path() {
        replace_file(me, &target).map_err(|e| format!("cannot copy shortshift.exe to {}: {e}", target.display()))?;
    }
    // `ss`, the short name (Windows has no other `ss` command)
    let short = dir.join("ss.exe");
    if me != short.as_path() {
        let _ = replace_file(me, &short);
    }
    register_uninstall(&dir);
    let ps = format!(
        "$d={}; $p=[Environment]::GetEnvironmentVariable('Path','User'); \
         if (-not (($p -split ';') -contains $d)) {{ [Environment]::SetEnvironmentVariable('Path', (($p.TrimEnd(';')) + ';' + $d).TrimStart(';'), 'User') }}",
        wsl::ps_quote(&dir.display().to_string())
    );
    let added = Command::new("powershell.exe").args(["-NoProfile", "-Command", &ps]).status_logged();
    if !added.is_ok_and(|s| s.success()) {
        say!(
            "warning: cannot add {} to your PATH; add it in Settings > System > About > Advanced system settings > Environment Variables",
            dir.display()
        );
    }

    Ok(())
}

/// The installed exe, as the distro should call it: the Programs copy setup made, or this
/// exe when winget manages it (or before the copy exists).
fn installed_exe() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(programs_dir()
        .map(|d| d.join("shortshift.exe"))
        .ok()
        .filter(|p| p.is_file() && !installed_by_winget(&me))
        .unwrap_or(me))
}

/// Inside the distro, what the Linux side needs from Windows: this exe's path (flash calls
/// its `attach-board`), VS Code's `bin` folder (the `code` command) and the `code` command
/// itself. The distro keeps Windows' PATH out (appendWindowsPath=false), so it cannot find
/// them on its own. Optional: a failure is a warning.
fn record_windows_paths(distro: &str) {
    let r = (|| {
        let exe = installed_exe()?;
        write_in_wsl(distro, "root", "mkdir -p /etc/shortshift && cat > /etc/shortshift/windows-exe", exe.display().to_string().as_bytes())?;
        for (e, rec) in [(Editor::VsCode, "vscode-bin"), (Editor::Codium, "codium-bin")] {
            if let Some(bin) = editor_cli(e).and_then(|c| c.parent().map(PathBuf::from)) {
                write_in_wsl(distro, "root", &format!("mkdir -p /etc/shortshift && cat > /etc/shortshift/{rec}"), bin.display().to_string().as_bytes())?;
            }
        }
        write_in_wsl(distro, "root", "mkdir -p /etc/shortshift && cat > /etc/shortshift/shortshift.schema.json", SCHEMA.as_bytes())?;
        for (name, shim) in [("code", CODE_SHIM), ("codium", CODIUM_SHIM)] {
            write_in_wsl(
                distro,
                "root",
                &format!("cat > /usr/local/bin/{name}.new && chmod 0755 /usr/local/bin/{name}.new && mv -f /usr/local/bin/{name}.new /usr/local/bin/{name}"),
                shim.as_bytes(),
            )?;
        }
        Ok::<(), String>(())
    })();
    // VS Code's WSL extension downloads its server with wget, which 0.1.0's system lacks
    let _ = wsl_out_within(
        &["-d", distro, "-u", "root", "--exec", "sh", "-c",
          "command -v wget >/dev/null || { apt-get update -qq && apt-get install -y -qq --no-install-recommends wget; }"],
        300,
    );
    if let Err(e) = r {
        say!("warning: {e}; `shortshift flash` inside the Linux system cannot attach the board, run it in PowerShell instead");
    }
}

/// The `code` command inside the distro (also in the rootfs image).
const CODE_SHIM: &str = include_str!("../../../images/wsl/code");
/// The `codium` command inside the distro (also in the rootfs image).
const CODIUM_SHIM: &str = include_str!("../../../images/wsl/codium");

/// Put this exe's Linux launcher in the distribution (`/usr/local/bin/shortshift` + `ss`),
/// with the Windows paths it needs.
fn install_launcher(distro: &str) -> Result<(), String> {
    let r = install_linux_launcher(distro);
    if r.is_ok() {
        record_windows_paths(distro);
    }
    r
}

fn install_linux_launcher(distro: &str) -> Result<(), String> {
    if LINUX_LAUNCHER.is_empty() {
        // dev builds embed none: the release's
        wsl_sh(
            distro,
            true,
            &format!("curl -fsSL {INSTALL_SH} | SHORTSHIFT_BIN_DIR=/usr/local/bin sh >/dev/null && ln -sf shortshift /usr/local/bin/ss"),
        )
    } else {
        write_in_wsl(
            distro,
            "root",
            "cat > /usr/local/bin/shortshift.new && chmod 0755 /usr/local/bin/shortshift.new \
             && mv -f /usr/local/bin/shortshift.new /usr/local/bin/shortshift && ln -sf shortshift /usr/local/bin/ss",
            LINUX_LAUNCHER,
        )
    }
}

/// The release URL, or `SHORTSHIFT_RELEASE_URL` (a mirror, or a local server in tests).
fn release_url() -> String {
    std::env::var("SHORTSHIFT_RELEASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| release_base!().to_string())
        .trim_end_matches('/')
        .to_string()
}

fn release_file(base: &str, folder: &str, file: &str) -> String {
    if base == release_base!() {
        if folder == "latest" {
            format!("{base}/latest/download/{file}")
        } else {
            format!("{base}/download/{folder}/{file}")
        }
    } else {
        format!("{base}/{folder}/{file}")
    }
}

/// A small text file from the release.
fn fetch_text(url: &str) -> Result<String, String> {
    let o = report::hidden(&mut Command::new("curl.exe"))
        .args(["-fsSL", "--retry", "3", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run curl.exe: {e}"))?;
    if !o.status.success() {
        return Err(format!("cannot fetch {url}: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn installed_by_winget(me: &std::path::Path) -> bool {
    me.to_string_lossy().to_ascii_lowercase().contains(r"\microsoft\winget\")
}

/// `shortshift update [--check] [--version X]`: this exe from the release (latest, or X to
/// roll back), checked, then run as `update-apply`, which installs itself and its Linux
/// launcher and updates the toolchains inside WSL.
fn update(args: &[String]) -> Result<i32, String> {
    let f = lifecycle::parse_flags(args, true)?;
    load_config().ok_or(NOT_SET_UP)?;
    if f.check {
        // the Linux launcher is this exe's version: it says what would change
        let mut fwd = vec!["update".to_string(), "--check".to_string()];
        if let Some(v) = &f.version {
            fwd.extend(["--version".to_string(), v.clone()]);
        }
        return forward(&fwd);
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = release_url();
    let (want, which) = match &f.version {
        Some(v) => (v.clone(), "requested"),
        None => {
            let url = release_file(&base, "latest", "VERSION");
            let v = lifecycle::parse_version_file(&fetch_text(&url)?).ok_or(format!("{url} names no version"))?;
            (v, "latest")
        }
    };
    let cur = lifecycle::VERSION;
    println!("shortshift {cur} is installed; {which}: {want}");
    let repin = || forward(&["update".to_string(), "--repin-only".to_string()]);
    if want == cur {
        println!("shortshift.exe is up to date");
        return repin();
    }
    if installed_by_winget(&me) {
        println!("winget manages this shortshift: run `winget upgrade shortshift`, then `shortshift update` for the toolchains");
        return Ok(1);
    }
    let dir = local_dir()?.join("update");
    let _ = std::fs::remove_dir_all(&dir); // an earlier update's download
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join(format!("shortshift-{want}.exe"));
    let url = release_file(&base, &format!("v{want}"), "shortshift.exe");
    println!("downloading {url}");
    download(&url, &exe).map_err(|e| format!("{e}; is {want} a released version?"))?;
    let want_sha = lifecycle::parse_sha_file(&fetch_text(&format!("{url}.sha256"))?)
        .ok_or(format!("{url}.sha256 is not a sha256 file"))?;
    let got = ps_value(&format!("(Get-FileHash -Algorithm SHA256 {}).Hash", wsl::ps_quote(&exe.display().to_string())))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if got != want_sha {
        let _ = std::fs::remove_file(&exe);
        return Err(format!("the downloaded shortshift.exe has sha256 {got}, the release says {want_sha}: not installing it"));
    }
    let st = Command::new(&exe)
        .arg("update-apply")
        .status()
        .map_err(|e| format!("cannot run the new shortshift.exe: {e}"))?;
    Ok(st.code().unwrap_or(1))
}

/// Run by the new exe that `update` downloaded: install it on the PATH (renaming the running
/// old one aside), put its Linux launcher in WSL, then update the toolchains there.
fn update_apply() -> Result<i32, String> {
    let c = load_config().ok_or(NOT_SET_UP)?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    add_self_to_path(&me)?;
    install_launcher(&c.distro)?;
    // the same repair setup makes: older Linux systems start a minute faster with it
    let _ = wsl_sh(&c.distro, true, DISTRO_REPAIR);
    println!("shortshift.exe and the Linux system's shortshift are now {}", lifecycle::VERSION);
    forward(&["update".to_string(), "--repin-only".to_string()])
}

/// Yes/no on the console, default no (uninstall's questions); `--yes` answers `yes_means`.
fn confirm(q: &str, yes: bool, yes_means: bool) -> bool {
    if yes {
        println!("{q} [{}]", if yes_means { "yes" } else { "no: --yes keeps it" });
        return yes_means;
    }
    print!("{q} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_ascii_lowercase().starts_with('y')
}


fn surfer_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Programs\Surfer"))
}

/// Whether an optional program setup can install is on this PC now.
fn extra_present(e: Extra) -> bool {
    match e {
        Extra::Usbipd => usbipd_installed(),
        // only the user install is setup's (it never installs the system-wide one)
        Extra::Vscode => editor_dir(Editor::VsCode).is_some_and(|d| d.join("unins000.exe").is_file()),
        Extra::Codium => editor_dir(Editor::Codium).is_some_and(|d| d.join("unins000.exe").is_file()),
        Extra::SurferExtension => [Editor::VsCode, Editor::Codium].into_iter().filter_map(editor_cli).any(|cli| {
            report::hidden(&mut Command::new("cmd.exe"))
                .arg("/c")
                .arg(&cli)
                .arg("--list-extensions")
                .stdin(Stdio::null())
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("surfer-project.surfer"))
        }),
        Extra::SurferApp => surfer_dir().is_some_and(|d| d.is_dir()),
    }
}

fn remove_extra(e: Extra, vscode_going: bool) -> Result<(), String> {
    match e {
        Extra::Usbipd => {
            let code = ps_value(
                "(Get-ItemProperty 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*' -ErrorAction SilentlyContinue \
                 | Where-Object { $_.DisplayName -like 'usbipd-win*' } | Select-Object -First 1).PSChildName",
            )
            .filter(|c| c.starts_with('{'));
            match code {
                Some(c) => elevated("msiexec.exe", &["/x", &c, "/qn", "/norestart"]),
                None => {
                    let st = Command::new("winget.exe").args(["uninstall", "--exact", "--id", "dorssel.usbipd-win"]).status();
                    if st.is_ok_and(|s| s.success()) { Ok(()) } else { Err("cannot find usbipd-win's uninstaller".into()) }
                }
            }
        }
        Extra::Vscode | Extra::Codium => {
            let ed = if e == Extra::Vscode { Editor::VsCode } else { Editor::Codium };
            let unins = editor_dir(ed).ok_or("LOCALAPPDATA is not set")?.join("unins000.exe");
            let st = Command::new(&unins)
                .args(["/VERYSILENT", "/NORESTART"])
                .status()
                .map_err(|e| format!("cannot run {}: {e}", unins.display()))?;
            if st.success() { Ok(()) } else { Err(format!("the {} uninstaller failed ({st})", ed.name())) }
        }
        // removing the editor takes its extensions along
        Extra::SurferExtension if vscode_going => Ok(()),
        Extra::SurferExtension => {
            for cli in [Editor::VsCode, Editor::Codium].into_iter().filter_map(editor_cli) {
                let st = Command::new("cmd.exe")
                    .arg("/c")
                    .arg(&cli)
                    .args(["--uninstall-extension", "surfer-project.surfer"])
                    .status()
                    .map_err(|e| e.to_string())?;
                if !st.success() {
                    return Err(format!("--uninstall-extension failed ({st})"));
                }
            }
            Ok(())
        }
        Extra::SurferApp => {
            if let Some(lnk) = ps_value("[Environment]::GetFolderPath('Programs')") {
                let _ = std::fs::remove_file(PathBuf::from(lnk).join("Surfer.lnk"));
            }
            let d = surfer_dir().ok_or("LOCALAPPDATA is not set")?;
            std::fs::remove_dir_all(&d).map_err(|e| format!("cannot remove {}: {e}", d.display()))
        }
    }
}

fn dir_size(p: &std::path::Path) -> u64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| dir_size(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// `shortshift uninstall` (also `--uninstall`, and Apps & Features' Uninstall): list what
/// setup made, ask, remove it; then ask about each optional program setup installed.
/// Console only, and not logged: the log's folder is one of the things removed.
fn uninstall(args: &[String]) -> Result<i32, String> {
    let f = lifecycle::parse_flags(args, false)?;
    let local = local_dir()?;
    let programs = programs_dir()?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let winget = installed_by_winget(&me);
    let cfg = load_config();
    let distro = cfg.as_ref().map_or_else(|| DISTRO.to_string(), |c| c.distro.clone());
    let registered = wsl_out(&["-l", "-q"]).map(|(_, t)| wsl::parse_distros(&t)).unwrap_or_default().contains(&distro);
    let recorded = lifecycle::parse_record(&std::fs::read_to_string(record_path()?).unwrap_or_default());
    let present = |e: Extra| extra_present(e);
    let offers = lifecycle::offers(&recorded, &present);
    let alone = lifecycle::left_alone(&recorded, &present);

    println!("shortshift uninstall removes:");
    if registered {
        let gb = dir_size(&local.join("wsl")) as f64 / (1u64 << 30) as f64;
        println!("  the shortshift Linux system (WSL distribution \"{distro}\", {gb:.1} GB): its toolchains, Docker and files");
        if let Some(c) = &cfg {
            println!("    including \\\\wsl$\\{distro}\\home\\{}: copy projects you keep there to Windows first", c.user);
        }
    }
    if !winget && programs.exists() {
        println!("  {} (shortshift.exe, ss.exe) and its entry in your PATH", programs.display());
    }
    if local.exists() {
        println!("  {} (setup's log, settings and downloads)", local.display());
    }
    println!("  shortshift's entry in Settings > Apps, and its Start menu entry");
    println!("Left in place: WSL itself, and your files outside the shortshift Linux system.");
    if !alone.is_empty() {
        let names: Vec<&str> = alone.iter().map(|e| e.label()).collect();
        println!("Also left in place (on this PC before setup, or not installed by it): {}", names.join(", "));
    }
    if !confirm("Remove shortshift?", f.yes, true) {
        println!("nothing removed");
        return Ok(0);
    }
    let extras: Vec<Extra> = offers
        .into_iter()
        .filter(|e| confirm(&format!("Also remove {} (setup installed it)?", e.label()), f.yes, false))
        .collect();

    let mut failed = Vec::new();
    if registered {
        let _ = wsl_out(&["--terminate", &distro]);
        match wsl_out_within(&["--unregister", &distro], 300) {
            Some((true, _)) => println!("removed the shortshift Linux system"),
            Some((false, t)) => failed.push(format!("wsl --unregister {distro}: {}", t.trim())),
            None => failed.push(format!("wsl --unregister {distro} did not finish")),
        }
    }
    let vscode_going = extras.contains(&Extra::Vscode) || extras.contains(&Extra::Codium);
    for e in &extras {
        match remove_extra(*e, vscode_going) {
            Ok(()) => println!("removed {}", e.label()),
            Err(err) => failed.push(format!("{}: {err}", e.label())),
        }
    }
    for args in [
        vec!["delete", lifecycle::UNINSTALL_KEY, "/f"],
        vec!["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce", "/v", "shortshift-setup", "/f"],
    ] {
        let _ = report::hidden(&mut Command::new("reg.exe")).args(args).stdin(Stdio::null()).output();
    }
    if !winget {
        let user_path = ps_value("[Environment]::GetEnvironmentVariable('Path','User')").unwrap_or_default();
        let new_path = lifecycle::path_without(&user_path, &programs.display().to_string());
        if new_path != lifecycle::path_without(&user_path, "") {
            let ps = format!("[Environment]::SetEnvironmentVariable('Path', '{}', 'User')", new_path.replace('\'', "''"));
            if ps_value(&ps).is_none() {
                failed.push(format!("removing {} from your PATH", programs.display()));
            }
        }
    }
    if let Some(lnk) = terminal_shortcut() {
        let _ = std::fs::remove_file(lnk);
    }
    if local.exists()
        && let Err(e) = std::fs::remove_dir_all(&local)
    {
        failed.push(format!("{}: {e}", local.display()));
    }
    if !winget && programs.exists() {
        if me.starts_with(&programs) {
            // this exe is running from there: delete the folder once it has exited (retried
            // for a few minutes: the window may wait for Enter first)
            let d = programs.display();
            let mut c = Command::new("cmd.exe");
            c.arg("/c").arg(format!(
                "for /l %i in (1,1,300) do @(if exist \"{d}\" (rmdir /s /q \"{d}\" 2>nul & ping -n 2 127.0.0.1 >nul))"
            ));
            report::spawn_detached(c);
        } else if let Err(e) = std::fs::remove_dir_all(&programs) {
            failed.push(format!("{}: {e}", programs.display()));
        }
    }
    if winget {
        println!("winget installed shortshift.exe: remove it with `winget uninstall shortshift`");
    }
    if failed.is_empty() {
        println!("shortshift is uninstalled.");
        Ok(0)
    } else {
        println!("uninstalled, except:");
        for f in &failed {
            println!("  {f}");
        }
        Ok(1)
    }
}

/// Whether this process has the console to itself (started from Explorer or Settings, not a
/// terminal): then the window closes on exit, so wait for Enter first.
fn own_console() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::GetConsoleProcessList;
        let mut pids = [0u32; 4];
        unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) <= 1 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Forward a command to shortshift inside WSL, from the current directory.
fn forward(args: &[String]) -> Result<i32, String> {
    let c = load_config().ok_or(NOT_SET_UP)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    // a cold `wsl.exe` boots the distro; systemd starts dockerd a few seconds later, so
    // wait for it before running shortshift (its builds need Docker)
    // up to a minute, then run regardless (doctor and friends must work without Docker)
    let script = "docker info >/dev/null 2>&1 || { echo 'shortshift: starting Docker in the shortshift Linux system ...' >&2; \
                  for i in $(seq 60); do docker info >/dev/null 2>&1 && break; sleep 1; done; }; \
                  exec /usr/local/bin/shortshift \"$@\"";
    let st = Command::new("wsl.exe")
        .args(["-d", &c.distro, "-u", &c.user, "--cd"])
        .arg(&cwd)
        .args(["--exec", "/bin/sh", "-c", script, "shortshift"])
        .args(wsl::translate_args(args))
        .status()
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    Ok(st.code().unwrap_or(1))
}

/// `shortshift examples` with no destination: into the WSL home (fast disk), not the
/// Windows directory the terminal happens to be in (`/mnt/c`, slow 9p).
fn examples_in_wsl() -> Result<i32, String> {
    let c = load_config().ok_or(NOT_SET_UP)?;
    let dest = format!("/home/{}/ss-examples", c.user);
    let code = forward(&["examples".to_string(), dest])?;
    if code == 0 {
        println!(
            "The examples are in \\\\wsl$\\{}\\home\\{}\\ss-examples (open it in Explorer, or run `codium .` there).\n\
             To build one: wsl -d {}, cd ~/ss-examples/rca, then shortshift sim or shortshift build",
            c.distro, c.user, c.distro
        );
    }
    Ok(code)
}

/// Start the shortshift Linux system and keep it up for a minute: `usbipd attach --wsl`
/// needs a running distribution, and after a restart nothing has started it yet.
fn start_distro(distro: &str) {
    let mut keep = Command::new("wsl.exe");
    keep.args(["-d", distro, "-u", "root", "--exec", "sleep", "90"]);
    report::spawn_detached(keep);
    for _ in 0..30 {
        let running = wsl_out_within(&["-l", "--running", "-q"], 10)
            .map(|(_, t)| wsl::parse_distros(&t))
            .unwrap_or_default();
        if running.iter().any(|d| d == distro) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// usbipd-win's exe: on the PATH, else where its installer puts it (a terminal or WSL
/// session started before it was installed has the old PATH).
fn usbipd_exe() -> String {
    let on_path = report::hidden(&mut Command::new("usbipd.exe"))
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());
    let installed = std::env::var_os("ProgramFiles")
        .map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from)
        .join(r"usbipd-win\usbipd.exe");
    if !on_path && installed.is_file() { installed.display().to_string() } else { "usbipd.exe".into() }
}

/// Whether usbipd-win runs, on the PATH or from its install folder. A terminal or logon
/// session older than the install has the old PATH: setup run again from there must not
/// reinstall it (that asks for administrator approval again).
fn usbipd_installed() -> bool {
    report::hidden(&mut Command::new(usbipd_exe()))
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success())
}

/// How long `usbipd attach --wsl` gets before the interop route is tried. A firewall that
/// drops the connection makes it wait for the TCP timeout rather than fail.
const ATTACH_WSL_SECS: u64 = 30;
/// How long the interop route gets to show the board as Attached (the first time it may
/// install usbip in the Linux system).
const TUNNEL_SECS: u64 = 120;

/// The board to WSL through `usb-tunnel` (usbipd-win on loopback, the bytes over WSL
/// interop): start it, then wait until usbipd-win lists the board as Attached.
fn attach_through_tunnel(usbipd: &str, busid: &str) -> Result<(), String> {
    if !usb_tunnel::usbipd_answers() {
        return Err("usbipd-win does not answer on 127.0.0.1:3240; is its service running? \
                    (`sc query usbipd`; reinstalling usbipd-win starts it)"
            .into());
    }
    let dir = local_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let log = dir.join("usb-tunnel.log");
    let mut child = usb_tunnel::start(busid, &log)?;
    let reason = || {
        let t = usb_tunnel::tail(&std::fs::read_to_string(&log).unwrap_or_default(), 3);
        if t.is_empty() { String::new() } else { format!(": {t}") }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(TUNNEL_SECS);
    while std::time::Instant::now() < deadline {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("the tunnel stopped ({st}){}", reason()));
        }
        let attached = Command::new(usbipd)
            .arg("list")
            .output()
            .ok()
            .and_then(|o| wsl::usbipd_find(&String::from_utf8_lossy(&o.stdout), PROGRAMMER))
            .is_some_and(|(_, state)| state.starts_with("Attached"));
        if attached {
            println!("[flash] the board is attached through WSL interop");
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let _ = child.kill();
    Err(format!("the board was not attached within {TUNNEL_SECS} seconds{}", reason()))
}

/// Attach the board's programmer to WSL (bind once, elevated; attach every session).
fn attach_programmer() -> Result<(), String> {
    let usbipd = usbipd_exe();
    let list = Command::new(&usbipd)
        .arg("list")
        .output()
        .map_err(|_| "flashing needs usbipd-win; run shortshift.exe setup in PowerShell to install it")?;
    let text = String::from_utf8_lossy(&list.stdout);
    let Some((busid, state)) = wsl::usbipd_find(&text, PROGRAMMER) else {
        return Err("no board found on USB (looked for the Basys3 programmer, FTDI 0403:6010); plug the board in and switch it on".into());
    };
    if state.starts_with("Attached") {
        return Ok(());
    }
    if state.starts_with("Not shared") {
        println!("[flash] sharing the board's USB with WSL (done once; Windows asks for administrator approval)");
        elevated(&usbipd, &["bind", "--busid", &busid])?;
    }
    let distro = load_config().map_or_else(|| DISTRO.to_string(), |c| c.distro);
    start_distro(&distro);
    let mut attach = Command::new(&usbipd);
    attach.args(["attach", "--wsl", "--busid", &busid]);
    match usb_tunnel::status_within(attach, ATTACH_WSL_SECS) {
        Ok(st) if st.success() => {}
        other => {
            let why = match other {
                Ok(st) => format!("failed ({st})"),
                Err(e) => e,
            };
            println!(
                "[flash] usbipd attach --wsl {why}; trying the route through WSL interop instead \
                 (it does not use the network, so a firewall cannot block it)"
            );
            attach_through_tunnel(&usbipd, &busid).map_err(|e| {
                format!(
                    "Windows could not hand the board to the shortshift Linux system.\n  \
                     usbipd attach --wsl: {why}\n  through WSL interop: {e}\n\
                     If an organisation manages this computer, ask its IT to allow inbound TCP \
                     port 3240 for usbipd-win on the \"vEthernet (WSL)\" adapter."
                )
            })?;
        }
    }
    // the board's udev rule (group plugdev) must apply before openFPGALoader opens it
    let _ = wsl_out_within(&["-d", &distro, "-u", "root", "--exec", "udevadm", "settle", "-t", "10"], 20);
    std::thread::sleep(std::time::Duration::from_secs(1));
    Ok(())
}

/// Double-clicked, the console window Windows opened is ours alone: let it go, so only the
/// installer window shows. From a terminal the console is shared, and stays.
fn hide_own_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
        let mut pids = [0u32; 4];
        if GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) <= 1 {
            FreeConsole();
        }
    }
}

/// Brings an older Linux system up to the current image's packages: pam_systemd (0.1.0-0.1.3
/// lack it; every WSL start waited a minute for a login session), git (the examples are
/// repositories) and usbip (0.1.6 and older; the board's route when a firewall blocks
/// `usbipd attach --wsl`). A no-op once all are there.
const DISTRO_REPAIR: &str = "{ grep -q pam_systemd /etc/pam.d/common-session && command -v git >/dev/null && command -v usbip >/dev/null; } || \
     { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq \
       --no-install-recommends libpam-systemd dbus-user-session git usbip; }";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("gui-demo") {
        return match gui::run(gui::demo_setup, gui::demo_examples, gui::demo_examples) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(1)
            }
        };
    }
    if !cfg!(windows) {
        eprintln!("this is the Windows front end; on Linux/macOS use the shortshift binary directly");
        return ExitCode::from(2);
    }
    let r = match args.first().map(String::as_str) {
        // typed in a terminal once set up: the Linux launcher's help, not the installer again
        None if !own_console() && load_config().is_some() => forward(&args),
        None | Some("--resume") => {
            if args.first().is_some() {
                gui::RESUME.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let _ = vivado::startup_detection();
            hide_own_console();
            return match gui::run(setup_logged, open_examples_gui, open_terminal_gui) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    // no window could open: fall back to the console setup
                    eprintln!("cannot open the installer window ({e}); running setup in this console");
                    ExitCode::from(if setup_logged().is_ok() { 0 } else { 1 })
                }
            };
        }
        Some("setup") => {
            if args.iter().any(|a| a == "--yes" || a == "-y") {
                ASSUME_YES.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let code = if setup_logged().is_ok() { 0 } else { 1 };
            pause();
            Ok(code)
        }
        Some("update") => update(&args[1..]),
        Some("update-apply") => update_apply(),
        Some("uninstall" | "--uninstall") => {
            let r = uninstall(&args[1..]);
            if own_console() && !args.iter().any(|a| a == "--yes" || a == "-y") {
                if let Err(e) = &r {
                    eprintln!("shortshift: {e}");
                }
                print!("\nPress Enter to close this window.");
                let _ = std::io::stdout().flush();
                let _ = std::io::stdin().lock().read_line(&mut String::new());
                return ExitCode::from(r.map_or(1, |c| c.clamp(0, 255) as u8));
            }
            r
        }
        Some("--version" | "-V") => {
            println!("shortshift.exe {}", lifecycle::VERSION);
            if load_config().is_some() { forward(&args) } else { Ok(0) }
        }
        Some("flash") => attach_programmer()
            .map_err(|e| {
                format!(
                    "{e}\nTo program the board from Windows instead, open the bitstream (under this \
                     project's build folder) in Digilent Adept or Vivado Hardware Manager."
                )
            })
            .and_then(|_| forward(&args)),
        // hidden: the Linux launcher's `shortshift flash` in the distro calls this
        Some("attach-board") => attach_programmer().map(|()| {
            println!("[flash] the board is attached to the shortshift Linux system");
            0
        }),
        Some("examples") if args.len() == 1 => examples_in_wsl(),
        // hidden: VSCodium's slang extension starts this as its language server
        Some("lsp") => load_config().ok_or_else(|| NOT_SET_UP.to_string()).and_then(|c| lsp_relay::run(&c.distro, &c.user)),
        // hidden: attach-board starts this detached when `usbipd attach --wsl` fails
        Some("usb-tunnel") if args.len() == 2 => {
            load_config().ok_or_else(|| NOT_SET_UP.to_string()).and_then(|c| usb_tunnel::run(&c.distro, &args[1]))
        }
        Some(_) => forward(&args),
    };
    match r {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("shortshift: {e}");
            ExitCode::from(1)
        }
    }
}
