//! `shortshift doctor`: check this machine for what building, simulating and flashing
//! need, and say how to fix each gap. Read-only.

use crate::ShortshiftHome;
use crate::toolchain_stubs::Toolchains;
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    /// Building and simulating need these.
    Required,
    /// Only `shortshift flash` needs these.
    Flash,
    /// Nice to have; never blocks anything.
    Optional,
}

pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub fix: Option<String>,
    pub section: Section,
}

fn out(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|k| crate::vault::machine::is_wsl_kernel(&k))
        .unwrap_or(false)
    {
        "wsl"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// Why `docker info` failed, from its stderr.
#[derive(Debug, PartialEq, Eq)]
pub enum DockerDown {
    /// The daemon runs but this user may not use its socket (not in the docker group, or
    /// added to it after this login session started).
    PermissionDenied,
    /// Nothing is listening on the socket.
    NotRunning,
    Other(String),
}

pub fn classify_docker_error(stderr: &str) -> DockerDown {
    let s = stderr.to_lowercase();
    if s.contains("permission denied") {
        DockerDown::PermissionDenied
    } else if s.contains("cannot connect") || s.contains("is the docker daemon running") || s.contains("no such file") {
        DockerDown::NotRunning
    } else {
        DockerDown::Other(stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string())
    }
}

/// `/etc/os-release` ID plus ID_LIKE, lowercased (e.g. "cachyos arch", "ubuntu debian").
pub(crate) fn distro_ids(os_release: &str) -> String {
    let mut ids = String::new();
    for l in os_release.lines() {
        if let Some(v) = l.strip_prefix("ID=").or_else(|| l.strip_prefix("ID_LIKE=")) {
            ids.push_str(&v.trim_matches('"').to_lowercase());
            ids.push(' ');
        }
    }
    ids
}

/// The command a Linux distro's own docs give for installing Docker.
pub fn docker_install_hint(os_release: &str) -> &'static str {
    let ids = distro_ids(os_release);
    let has = |id: &str| ids.split_whitespace().any(|w| w == id);
    if has("arch") {
        "sudo pacman -S docker && sudo systemctl enable --now docker"
    } else if has("debian") || has("ubuntu") {
        "sudo apt install docker.io"
    } else if has("fedora") {
        // not tested there (SELinux labels on the project mounts): the vendor's guide only
        "install Docker Engine: https://docs.docker.com/engine/install/fedora/ (shortshift is not tested on Fedora yet)"
    } else if has("suse") || has("opensuse") {
        "sudo zypper install docker && sudo systemctl enable --now docker"
    } else {
        "install Docker Engine: https://docs.docker.com/engine/install/"
    }
}

/// After a command failed: when the cause is Docker refusing this login, or not running,
/// the two lines doctor prints for it (what is wrong, then the fix). None when Docker works
/// or is not installed (that has its own message).
pub fn docker_failure_note() -> Option<String> {
    out("docker", &["--version"])?;
    let (ok, detail, fix) = docker_check(platform());
    if ok || !detail.starts_with("installed, but") {
        return None;
    }
    Some(docker_note(&detail, fix.as_deref().unwrap_or("run `shortshift doctor`")))
}

/// The note's text: Docker's state and the fix, in doctor's words.
pub fn docker_note(detail: &str, fix: &str) -> String {
    format!("Docker is {detail}.\n  fix: {fix}")
}

/// The fix for "permission denied" on the docker socket: whether the user is already in the
/// docker group (just not in this session) decides between re-login and usermod.
pub fn docker_group_hint(user: &str, etc_group: &str, session_groups: &str) -> String {
    let member = etc_group.lines().any(|l| {
        let f: Vec<&str> = l.split(':').collect();
        f.first() == Some(&"docker") && f.get(3).is_some_and(|m| m.split(',').any(|u| u.trim() == user))
    });
    let in_session = session_groups.split_whitespace().any(|g| g == "docker");
    if member && !in_session {
        "you are in the docker group, but this login started before that: log out and back in \
         (or run `newgrp docker` in this terminal)"
            .into()
    } else {
        "sudo usermod -aG docker $USER, then log out and back in".into()
    }
}

pub(crate) fn docker_check(plat: &str) -> (bool, String, Option<String>) {
    let Some(version) = out("docker", &["--version"]) else {
        let fix = match plat {
            "macos" => "install Docker Desktop, OrbStack or Colima, and start it".to_string(),
            "wsl" => "enable Docker Desktop's WSL integration, or install Docker Engine inside WSL".into(),
            _ => docker_install_hint(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()).into(),
        };
        return (false, "not installed".into(), Some(fix));
    };
    let info = Command::new("docker").args(["info", "--format", "{{.ServerVersion}} {{.Architecture}}"]).output();
    match info {
        Ok(o) if o.status.success() => (true, String::from_utf8_lossy(&o.stdout).trim().to_string(), None),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            match classify_docker_error(&err) {
                DockerDown::PermissionDenied => {
                    let user = std::env::var("USER").unwrap_or_default();
                    let fix = docker_group_hint(
                        &user,
                        &std::fs::read_to_string("/etc/group").unwrap_or_default(),
                        &out("id", &["-nG"]).unwrap_or_default(),
                    );
                    (false, "installed, but this login cannot access Docker (permission denied)".into(), Some(fix))
                }
                DockerDown::NotRunning => {
                    let fix = match plat {
                        "macos" => "start Docker Desktop (or OrbStack / Colima)",
                        "wsl" => "start Docker Desktop, or `sudo service docker start` inside WSL",
                        _ => "sudo systemctl enable --now docker",
                    };
                    (false, "installed, but not running".into(), Some(fix.into()))
                }
                DockerDown::Other(e) => (false, format!("not working: {e}"), Some(format!("check `docker info` ({version})"))),
            }
        }
        Err(e) => (false, format!("cannot run docker: {e}"), None),
    }
}

pub fn checks(home: &ShortshiftHome) -> Vec<Check> {
    use Section::*;
    let plat = platform();
    let mut c = Vec::new();
    let mut add = |section: Section, name: &str, ok: bool, detail: String, fix: Option<String>| {
        c.push(Check { name: name.into(), ok, detail, fix, section })
    };

    add(Required, "platform", plat != "other", plat.to_string(), Some("use Linux, WSL2 or macOS".into()));

    let (ok, detail, fix) = docker_check(plat);
    add(Required, "docker", ok, detail, fix);

    // one toolchain is enough: the first installed one is the required line, the rest optional
    let mut installed = Vec::new();
    let mut missing = Vec::new();
    for t in [Toolchains::Openxc7, Toolchains::Opensstore] {
        let img = crate::images::installed(home, t).ok().flatten();
        let present = ok
            && img
                .as_ref()
                .is_some_and(|i| out("docker", &["image", "inspect", "--format", "{{.Id}}", &i.image_id]).is_some());
        match (&img, present) {
            (Some(i), true) => installed.push(format!("{t} (image {})", i.image_id.get(7..19).unwrap_or(&i.image_id))),
            (Some(_), false) if ok => missing.push((t, "installed, but its image is gone from docker")),
            _ => missing.push((t, "not installed")),
        }
    }
    if installed.is_empty() {
        // the required line already says to install openxc7; do not list it twice
        missing.retain(|(t, _)| *t != Toolchains::Openxc7);
        add(Required, "toolchain", false, "none installed".into(), Some("shortshift install openxc7".into()));
    } else {
        add(Required, "toolchain", true, installed.join(", "), None);
    }
    // what the installed toolchains, add-ons and chip databases lag behind this launcher's pins
    if let Ok(steps) = crate::update::local_plan(home) {
        let behind: Vec<String> = crate::update::behind(&steps).iter().map(|s| s.item.what.to_string()).collect();
        if !steps.is_empty() {
            add(
                Optional,
                "up to date",
                behind.is_empty(),
                if behind.is_empty() { "matches this launcher's pins".into() } else { format!("older than the pins: {}", behind.join(", ")) },
                Some("shortshift update".into()),
            );
        }
    }

    // CRLF (files saved by Windows editors, or git autocrlf) breaks make recipes and shell
    // scripts inside WSL/Linux; yosys does not mind, so only those are checked.
    if let Ok(cwd) = std::env::current_dir()
        && cwd.join("shortshift.toml").is_file()
    {
        let crlf = crlf_files(&cwd);
        add(
            Required,
            "line endings",
            crlf.is_empty(),
            if crlf.is_empty() { "LF".into() } else { format!("CRLF in {}", crlf.join(", ")) },
            Some("convert to LF (e.g. `sed -i 's/\\r$//' <file>`; `git config core.autocrlf input`)".into()),
        );
    }

    let ofl = out("openFPGALoader", &["--Version"]).or_else(|| out("which", &["openFPGALoader"]));
    let ofl_ok = ofl.is_some() || plat == "linux";
    add(
        Flash,
        "openFPGALoader",
        ofl_ok,
        ofl.unwrap_or_else(|| {
            if plat == "linux" { "in the toolchain image".into() } else { "not found".into() }
        }),
        Some(
            match plat {
                "macos" => "brew install openfpgaloader",
                "wsl" => "apt install openfpgaloader in WSL, and attach the board with usbipd-win",
                _ => "install openFPGALoader (your distro's package)",
            }
            .into(),
        ),
    );
    // Digilent boards enumerate as an FTDI FT2232 (0403:6010).
    if let Some(seen) = out("lsusb", &[]).map(|s| s.contains("0403:6010")) {
        add(
            Flash,
            "board",
            seen,
            if seen { "FTDI programmer on USB".into() } else { "none on USB".into() },
            Some(
                if plat == "wsl" {
                    "usbipd list; usbipd attach --wsl --busid <id> (Windows side)"
                } else {
                    "plug in the board and switch it on"
                }
                .into(),
            ),
        );
    }

    for (t, why) in missing {
        add(Optional, &t.to_string(), false, why.into(), Some(format!("shortshift install {t}")));
    }
    let vivado = std::env::var("VIVADO_BIN").ok().or_else(|| out("which", &["vivado"]));
    add(
        Optional,
        "vivado",
        vivado.is_some(),
        vivado.unwrap_or_else(|| "not found".into()),
        Some(
            if plat == "macos" {
                "no macOS build; the vivado backend needs Linux or WSL"
            } else {
                "put vivado on PATH or set VIVADO_BIN"
            }
            .into(),
        ),
    );
    // the examples' Makefiles want make; prepare hooks and generators run in the toolchain
    // image, so python3 is only for a source checkout with no image
    let make = out("make", &["--version"]).and_then(|v| v.lines().next().map(str::to_string));
    add(
        Optional,
        "make",
        make.is_some(),
        make.unwrap_or_else(|| "not found".into()),
        Some(if plat == "macos" { "xcode-select --install" } else { "your distro's make package" }.into()),
    );
    // the editor and waveform viewer `shortshift setup` offers; on WSL they live on the
    // Windows side, which shortshift.exe's setup owns and this cannot see
    if plat != "wsl" {
        // VSCodium (the course's editor), else VS Code when that is the one installed
        let (editor, cli) = match crate::setup::codium_path() {
            Some(c) => (crate::editors::Editor::Codium, Some(c)),
            None => match crate::setup::code_path() {
                Some(c) => (crate::editors::Editor::VsCode, Some(c)),
                None => (crate::editors::Editor::Codium, None),
            },
        };
        let exts = cli.as_deref().map(crate::setup::installed_extensions).unwrap_or_default();
        for ch in editor_checks_for(editor, cli.as_deref(), &exts, crate::setup::surfer_path(home).as_deref()) {
            add(ch.section, &ch.name, ch.ok, ch.detail, ch.fix);
        }
    }
    let py = out("python3", &["--version"]);
    add(
        Optional,
        "python3",
        py.is_some(),
        py.unwrap_or_else(|| "not found".into()),
        Some(if plat == "macos" { "xcode-select --install" } else { "your distro's python3 package" }.into()),
    );
    c
}

/// The editor lines for `e` (VS Code, or VSCodium when only that is installed), and
/// Surfer's when it is installed (an extra tool, not a gap when absent).
pub fn editor_checks_for(
    e: crate::editors::Editor,
    code: Option<&std::path::Path>,
    exts: &[String],
    surfer: Option<&std::path::Path>,
) -> Vec<Check> {
    use crate::editors::Editor;
    use crate::setup::tilde;
    let (name, name_ext, fix) = match e {
        Editor::VsCode => ("vscode", "vscode ext", "shortshift setup --with code"),
        Editor::Codium => ("vscodium", "vscodium ext", "shortshift setup --with codium"),
    };
    let want = e.extensions();
    let missing: Vec<&str> = want.iter().copied().filter(|x| !exts.contains(&x.to_lowercase())).collect();
    let mut c = Vec::new();
    let mut add = |name: &str, ok: bool, detail: String, fix: &str| {
        c.push(Check { name: name.into(), ok, detail, fix: Some(fix.into()), section: Section::Optional })
    };
    add(name, code.is_some(), code.map(tilde).unwrap_or_else(|| "not found".into()), fix);
    if code.is_some() {
        let all = "slang, Vaporview, TOML";
        add(
            name_ext,
            missing.is_empty(),
            if missing.is_empty() { all.into() } else { format!("{} of {} missing", missing.len(), want.len()) },
            fix,
        );
    }
    if let Some(p) = surfer {
        add("surfer", true, tilde(p), "shortshift setup --with surfer");
    }
    c
}

/// Lines `shortshift setup` fixes when they fail. VS Code itself is a choice, not a gap:
/// its missing line alone does not suggest setup.
pub fn setup_fixes(check: &Check) -> bool {
    matches!(check.name.as_str(), "toolchain" | "opensstore" | "vscode ext" | "vscodium ext")
}

/// "run `shortshift setup` to fix the items marked --", when setup would fix something.
/// None on WSL, where setup is shortshift.exe's.
pub fn setup_hint(checks: &[Check], plat: &str, bad: &str, skip: &str) -> Option<String> {
    if plat == "wsl" {
        return None;
    }
    // without Docker setup cannot install a toolchain, and doctor's docker fix comes first
    let docker_down = checks.iter().any(|c| c.name == "docker" && !c.ok);
    let gaps: Vec<&Check> = checks
        .iter()
        .filter(|c| !c.ok && setup_fixes(c))
        .filter(|c| !(docker_down && matches!(c.name.as_str(), "toolchain" | "opensstore")))
        .collect();
    if gaps.is_empty() {
        return None;
    }
    let required = gaps.iter().any(|c| c.section == Section::Required);
    let optional = gaps.iter().any(|c| c.section != Section::Required);
    let marks = match (required, optional) {
        (true, true) => format!("{bad} and {skip}"),
        (true, false) => bad.to_string(),
        _ => skip.to_string(),
    };
    Some(format!("run `shortshift setup` to fix the items marked {marks}"))
}

/// Make, shell and Python files in `project` (top level) that contain CRLF.
pub fn crlf_files(project: &std::path::Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(project) else { return vec![] };
    let mut out: Vec<String> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n == "Makefile" || n.ends_with(".mk") || n.ends_with(".sh") || n.ends_with(".py")
        })
        .filter(|p| std::fs::read(p).is_ok_and(|b| b.windows(2).any(|w| w == b"\r\n")))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    out.sort();
    out
}

/// Print the checks; true when this machine can build (docker up + one toolchain image).
pub fn report(home: &ShortshiftHome) -> bool {
    report_with(home, true)
}

/// `report`, with or without the closing "run `shortshift setup`" line (setup prints this
/// report as its summary, so it leaves that line out).
pub fn report_with(home: &ShortshiftHome, suggest_setup: bool) -> bool {
    use crate::style::*;
    let checks = checks(home);
    println!("{} {}\n", bold("shortshift doctor"), dim(&format!("(shortshift {})", crate::release::VERSION)));
    for (section, title) in [(Section::Required, ""), (Section::Flash, "for flashing"), (Section::Optional, "optional")] {
        let rows: Vec<&Check> = checks.iter().filter(|c| c.section == section).collect();
        if rows.is_empty() {
            continue;
        }
        if !title.is_empty() {
            println!("\n{}", bold(title));
        }
        for ch in rows {
            let required = section == Section::Required;
            let mark = if ch.ok { mark_ok() } else if required { mark_bad() } else { mark_skip() };
            let name = format!("{:<15}", ch.name);
            let fix = ch.fix.as_deref().filter(|_| !ch.ok);
            match (required, fix) {
                // required gaps: the fix on its own line, where it cannot be missed
                (true, Some(f)) => {
                    println!("  {mark} {name} {}", yellow(&ch.detail));
                    println!("      {} {}", dim("fix:"), cyan(f));
                }
                (false, Some(f)) => println!("  {mark} {name} {:<18} {}", ch.detail, dim(f)),
                (_, None) => println!("  {mark} {name} {}", ch.detail),
            }
        }
    }
    let ok = |n: &str| checks.iter().any(|c| c.name == n && c.ok);
    let ready = ok("platform") && ok("docker") && ok("toolchain");
    println!();
    if ready {
        println!("{} in a project folder, run `shortshift sim` or `shortshift build`.", green(&bold("ready:")));
    } else {
        println!("{} fix the {} lines above, then run `shortshift doctor` again.", red(&bold("not ready:")), mark_bad());
    }
    if suggest_setup && let Some(h) = setup_hint(&checks, platform(), &mark_bad(), &mark_skip()) {
        println!("{h}");
    }
    ready
}

#[cfg(test)]
#[path = "tests/doctor_tests.rs"]
mod tests;
