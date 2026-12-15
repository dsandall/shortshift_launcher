//! Launcher releases: the version this launcher is, the versions the release site offers,
//! and replacing this binary with another version's (`shortshift update`).
//!
//! Launcher assets live on GitHub Releases: `latest/download/<asset>` for the newest and
//! `download/v<X.Y.Z>/<asset>` for a pinned version. The separate `images` release holds
//! content-named toolchain tarballs. `SHORTSHIFT_RELEASE_URL` selects a mirror with the
//! historical `<base>/latest` and `<base>/vX.Y.Z` layout.

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// This launcher's version (Cargo's).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Versioned launcher assets live on GitHub Releases. `SHORTSHIFT_RELEASE_URL` still
/// selects a mirror with the historical `<base>/latest` and `<base>/vX.Y.Z` layout.
pub const DEFAULT_RELEASE_URL: &str =
    "https://github.com/dsandall/shortshift_launcher/releases";

/// A release version: `MAJOR.MINOR.PATCH` with an optional `-pre` tag, written with or
/// without a leading `v`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Result<Version, String> {
        let t = s.trim();
        let t = t.strip_prefix('v').unwrap_or(t);
        let bad = || format!("{s:?} is not a version (want X.Y.Z, e.g. 0.1.0)");
        let (core, pre) = match t.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (t, None),
        };
        let nums: Vec<u64> = core
            .split('.')
            .map(|p| {
                if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                    None
                } else {
                    p.parse().ok()
                }
            })
            .collect::<Option<_>>()
            .ok_or_else(bad)?;
        let &[major, minor, patch] = nums.as_slice() else { return Err(bad()) };
        if let Some(p) = pre
            && (p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
        {
            return Err(bad());
        }
        Ok(Version { major, minor, patch, pre: pre.map(str::to_string) })
    }

    /// This launcher's version.
    pub fn current() -> Version {
        Version::parse(VERSION).expect("the Cargo version parses")
    }

    /// The release folder holding this version's files: `v0.2.0`.
    pub fn folder(&self) -> String {
        format!("v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(p) = &self.pre {
            write!(f, "-{p}")?;
        }
        Ok(())
    }
}

/// Semver precedence: a pre-release sorts before its release; pre-release identifiers
/// compare numerically when both are numbers, else as text, and numbers sort first.
fn cmp_pre(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.split('.'), b.split('.'));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    _ => p.cmp(q),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(o.major, o.minor, o.patch)).then_with(|| {
            match (&self.pre, &o.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => cmp_pre(a, b),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// `latest/VERSION`: the first line that is not blank or a `#` comment.
pub fn parse_version_file(text: &str) -> Result<Version, String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .ok_or("the release's VERSION file is empty")?;
    Version::parse(line)
}

/// The sha256 in a `.sha256` file (`sha256sum` output: `<hex>  <name>`, or the bare hex).
pub fn parse_sha_file(text: &str) -> Result<String, String> {
    let hex = text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hex)
    } else {
        Err(format!("not a sha256 file: {:?}", text.chars().take(80).collect::<String>()))
    }
}

/// The release asset name for this machine's launcher (install.sh's names).
pub fn target() -> Option<&'static str> {
    target_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn target_for(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        _ => return None,
    })
}

/// The release site.
pub struct Release {
    pub base: String,
}

impl Release {
    pub fn from_env() -> Release {
        let base = std::env::var(crate::image_tarball::URL_ENV)
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_RELEASE_URL.to_string());
        Release { base: base.trim_end_matches('/').to_string() }
    }

    pub fn url(&self, folder: &str, file: &str) -> String {
        if self.base == DEFAULT_RELEASE_URL {
            if folder == "latest" {
                format!("{}/latest/download/{file}", self.base)
            } else {
                format!("{}/download/{folder}/{file}", self.base)
            }
        } else {
            format!("{}/{folder}/{file}", self.base)
        }
    }

    /// The newest version (`latest/VERSION`).
    pub fn latest(&self) -> Result<Version, String> {
        let url = self.url("latest", "VERSION");
        parse_version_file(&fetch_text(&url)?).map_err(|e| format!("{url}: {e}"))
    }

    /// The pins version `v` embeds, when the release has them.
    pub fn pins_text(&self, v: &Version) -> Option<String> {
        fetch_text(&self.url(&v.folder(), "images.toml")).ok()
    }

    /// Download version `v` of the launcher for `target` into `dir`, check its sha256 and
    /// that it says it is `v`. Returns the binary's path (inside `dir`).
    pub fn download_launcher(&self, v: &Version, target: &str, dir: &Path) -> Result<PathBuf, String> {
        let asset = format!("shortshift-{target}.tar.gz");
        let url = self.url(&v.folder(), &asset);
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let tgz = dir.join(&asset);
        println!("downloading {url}");
        let mut c = Command::new("curl");
        c.args(["-fsSL", "--retry", "3", "--connect-timeout", "30", "-o"]).arg(&tgz).arg(&url);
        crate::run_checked(c, &format!("download of {url}"))
            .map_err(|e| format!("{e}. Is {v} a released version? (`shortshift update --check` lists the latest)"))?;
        let want = parse_sha_file(&fetch_text(&format!("{url}.sha256"))?)?;
        let got = svelab::sha256_file(&tgz).map_err(|e| format!("cannot hash {}: {e}", tgz.display()))?;
        if got != want {
            return Err(format!("{asset} has sha256 {got}, the release says {want}: not installing it"));
        }
        let mut t = Command::new("tar");
        t.arg("-xzf").arg(&tgz).arg("-C").arg(dir);
        crate::run_checked(t, &format!("unpacking {asset}"))?;
        let bin = dir.join(format!("shortshift-{target}")).join("shortshift");
        let says = Command::new(&bin)
            .arg("--version")
            .output()
            .map_err(|e| format!("cannot run the downloaded launcher {}: {e}", bin.display()))?;
        let says = String::from_utf8_lossy(&says.stdout);
        let got = says.split_whitespace().nth(1).map(Version::parse).transpose().ok().flatten();
        if got.as_ref() != Some(v) {
            return Err(format!("the downloaded launcher says {:?}, not shortshift {v}", says.trim()));
        }
        Ok(bin)
    }
}

/// A small text file from the release (curl; fails on HTTP errors).
pub fn fetch_text(url: &str) -> Result<String, String> {
    let o = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--connect-timeout", "30", url])
        .output()
        .map_err(|e| format!("cannot run curl ({e}); install curl"))?;
    if !o.status.success() {
        return Err(format!(
            "cannot fetch {url}: {}",
            String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("curl: ")
        ));
    }
    String::from_utf8(o.stdout).map_err(|_| format!("{url} is not text"))
}

/// This launcher's own file, with symlinks (the `ss` link) resolved.
pub fn current_exe() -> Result<PathBuf, String> {
    let p = std::env::current_exe().map_err(|e| format!("cannot find this launcher's file: {e}"))?;
    p.canonicalize().map_err(|e| format!("cannot resolve {}: {e}", p.display()))
}

/// Put `new` in place of `exe` atomically: copy it beside `exe` (same filesystem), make it
/// executable, rename it over. A running launcher keeps its open file; the next start is
/// the new one. The `ss` link points at the name, so it follows.
pub fn replace_exe(new: &Path, exe: &Path) -> Result<(), String> {
    let dir = exe.parent().ok_or_else(|| format!("{} has no folder", exe.display()))?;
    let tmp = dir.join(format!(".shortshift.new-{}", std::process::id()));
    let hint = |e: std::io::Error| {
        format!(
            "cannot write in {} ({e}): the launcher there is not yours to replace; \
             reinstall with install.sh, or run the update as the owner of that folder",
            dir.display()
        )
    };
    std::fs::copy(new, &tmp).map_err(hint)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(hint)?;
    }
    std::fs::rename(&tmp, exe).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        hint(e)
    })
}

#[cfg(test)]
#[path = "tests/release_tests.rs"]
mod tests;
