//! The pure half of `shortshift update` and `shortshift uninstall` on Windows: what setup
//! recorded it installed, release versions, the user PATH edit, the Apps & Features entry,
//! and which optional programs uninstall offers to remove. main.rs runs the commands.

/// This exe's version; the Linux launcher it embeds has the same one.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Optional programs setup can install. Uninstall offers to remove only those setup
/// recorded installing, never ones that were already on the PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Extra {
    /// usbipd-win (the MSI, or winget).
    Usbipd,
    /// Visual Studio Code (user install), with the WSL extension setup added to it.
    Vscode,
    /// Surfer as a VS Code extension.
    SurferExtension,
    /// Surfer's own app in %LOCALAPPDATA%\Programs\Surfer, with a Start menu entry.
    SurferApp,
    /// VSCodium (user install), with the extensions setup added to it.
    Codium,
}

impl Extra {
    pub const ALL: [Extra; 5] = [Extra::Usbipd, Extra::Vscode, Extra::SurferExtension, Extra::SurferApp, Extra::Codium];

    pub fn key(self) -> &'static str {
        match self {
            Extra::Usbipd => "usbipd-win",
            Extra::Vscode => "vscode",
            Extra::SurferExtension => "surfer-extension",
            Extra::SurferApp => "surfer-app",
            Extra::Codium => "vscodium",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Extra::Usbipd => "usbipd-win (USB flashing)",
            Extra::Vscode => "Visual Studio Code",
            Extra::SurferExtension => "Surfer's editor extension",
            Extra::SurferApp => "the Surfer waveform viewer",
            Extra::Codium => "VSCodium",
        }
    }

    pub fn from_key(k: &str) -> Option<Extra> {
        Extra::ALL.into_iter().find(|e| e.key() == k.trim())
    }
}

/// `installed.txt`: one key per line, what setup itself installed. Unknown lines are kept
/// out (a newer setup's keys mean nothing here).
pub fn parse_record(text: &str) -> Vec<Extra> {
    let mut v: Vec<Extra> = text.lines().filter_map(Extra::from_key).collect();
    v.sort();
    v.dedup();
    v
}

pub fn record_with(text: &str, e: Extra) -> String {
    let mut v = parse_record(text);
    v.push(e);
    v.sort();
    v.dedup();
    v.iter().map(|e| format!("{}\n", e.key())).collect()
}

/// What uninstall offers: recorded and still present.
pub fn offers(recorded: &[Extra], present: &dyn Fn(Extra) -> bool) -> Vec<Extra> {
    recorded.iter().copied().filter(|e| present(*e)).collect()
}

/// Present but not recorded: left alone, and said so.
pub fn left_alone(recorded: &[Extra], present: &dyn Fn(Extra) -> bool) -> Vec<Extra> {
    Extra::ALL.into_iter().filter(|e| present(*e) && !recorded.contains(e)).collect()
}

/// A release version, compared as text after trimming a leading `v` (update only needs to
/// know whether it differs).
pub fn norm_version(s: &str) -> Option<String> {
    let t = s.trim();
    let t = t.strip_prefix('v').unwrap_or(t);
    let core = t.split('-').next().unwrap_or("");
    let ok = core.split('.').count() == 3 && core.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| t.to_string())
}

/// `latest/VERSION`: the first line that is not blank or a comment.
pub fn parse_version_file(text: &str) -> Option<String> {
    text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).and_then(norm_version)
}

/// The sha256 in a `.sha256` file (`<hex>  <name>` or bare hex), lowercase.
pub fn parse_sha_file(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// The user PATH value without `dir` (compared case-insensitively, trailing `\` ignored).
pub fn path_without(path: &str, dir: &str) -> String {
    let norm = |s: &str| s.trim().trim_end_matches('\\').to_ascii_lowercase();
    let d = norm(dir);
    path.split(';').filter(|p| !p.trim().is_empty() && norm(p) != d).collect::<Vec<_>>().join(";")
}

/// Apps & Features' entry: `HKCU\…\Uninstall\shortshift` values, (name, type, data).
pub const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\shortshift";

pub fn uninstall_values(dir: &str, version: &str) -> Vec<(&'static str, &'static str, String)> {
    let exe = format!(r"{}\shortshift.exe", dir.trim_end_matches('\\'));
    vec![
        ("DisplayName", "REG_SZ", "shortshift".into()),
        ("DisplayVersion", "REG_SZ", version.into()),
        ("Publisher", "REG_SZ", "shortshift".into()),
        ("DisplayIcon", "REG_SZ", exe.clone()),
        ("InstallLocation", "REG_SZ", dir.into()),
        ("UninstallString", "REG_SZ", format!("\"{exe}\" uninstall")),
        ("QuietUninstallString", "REG_SZ", format!("\"{exe}\" uninstall --yes")),
        ("NoModify", "REG_DWORD", "1".into()),
        ("NoRepair", "REG_DWORD", "1".into()),
    ]
}

/// Files a self-replacement leaves beside the exes (`shortshift.exe.old-<n>`): a running exe
/// cannot be overwritten, only renamed aside, and is deleted on a later run.
pub fn is_left_over(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    (n.starts_with("shortshift.exe.old") || n.starts_with("ss.exe.old")) && !n.ends_with(".exe")
}

/// `update`'s and `uninstall`'s flags (anything else is an error).
#[derive(Debug, Default, PartialEq)]
pub struct Flags {
    pub check: bool,
    pub yes: bool,
    pub version: Option<String>,
}

pub fn parse_flags(args: &[String], allow_version: bool) -> Result<Flags, String> {
    let mut f = Flags::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--check" if allow_version => f.check = true,
            "--yes" | "-y" => f.yes = true,
            "--version" if allow_version => {
                let v = it.next().ok_or("--version needs a version, e.g. --version 0.1.0")?;
                f.version = Some(norm_version(v).ok_or_else(|| format!("{v:?} is not a version (X.Y.Z)"))?);
            }
            s if allow_version && s.starts_with("--version=") => {
                let v = &s["--version=".len()..];
                f.version = Some(norm_version(v).ok_or_else(|| format!("{v:?} is not a version (X.Y.Z)"))?);
            }
            other => return Err(format!("unknown option {other:?}")),
        }
    }
    Ok(f)
}

#[cfg(test)]
#[path = "tests/lifecycle_tests.rs"]
mod tests;
