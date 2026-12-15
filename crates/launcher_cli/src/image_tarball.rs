//! Image tarballs: toolchain images and chipdb packages installed from `docker save`
//! archives instead of a container registry. A pin names one per architecture
//! (`[<pin>.tarball.<arch>]` in `modules/images.toml`), written by
//! `scripts/image_tarballs.py`.
//!
//! The launcher looks for the file in the image cache (`<home>/image-cache`, e.g. `~/.shortshift/image-cache`;
//! Windows setup copies the files it finds beside `shortshift.exe` there, and an offline
//! Linux or macOS machine can be given them the same way), else downloads it from the
//! release ([`DEFAULT_URL`], or `SHORTSHIFT_RELEASE_URL`) into the cache, resuming a partial
//! download. It checks the file's sha256 before `docker load` and the loaded image's ID
//! after. The archive tags the image as the pin's `ref`, so nothing past the install
//! knows how the image arrived.
//!
//! A toolchain's tarball leaves out the layers it shares with the base image
//! (`layers_from = "base"`): the base loads first, and `docker load` skips layers the
//! daemon already has without reading them (graphdriver and containerd stores both).

use crate::ShortshiftHome;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::io::{IsTerminal, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Where release tarballs are downloaded from (`<this>/<file>`): the GitHub `images`
/// release. File names carry their content's sha, so files are only added.
pub const DEFAULT_URL: &str =
    "https://github.com/dsandall/shortshift_launcher/releases/download/images/";

/// Overrides [`DEFAULT_URL`] (a mirror, or a local server while testing a release).
pub const URL_ENV: &str = "SHORTSHIFT_RELEASE_URL";

/// One architecture's tarball of a pinned image.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tarball {
    /// The release asset's file name (also its name in the image cache).
    pub file: String,
    /// sha256 of the file, hex.
    pub sha256: String,
    /// The image's config digest: the ID a graphdriver daemon (Debian's docker.io, the WSL
    /// distribution) reports after loading it.
    pub image_id: String,
    /// The archive's manifest digest: the ID a containerd-store daemon (Docker 29 and
    /// Docker Desktop by default) reports instead.
    pub manifest: String,
    /// The pin whose image this tarball's leading layers come from; it is loaded first.
    #[serde(default)]
    pub layers_from: Option<String>,
    /// The file's size in bytes, for download progress.
    #[serde(default)]
    pub size: Option<u64>,
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(is_hex64)
}

impl Tarball {
    /// Reject a malformed entry before anything touches the disk or the network.
    pub fn validate(&self) -> Result<(), String> {
        let f = &self.file;
        if f.is_empty() || f.starts_with('.') || f.contains(['/', '\\']) {
            return Err(format!("tarball file {f:?} must be a plain file name"));
        }
        if !is_hex64(&self.sha256) {
            return Err(format!("tarball {f}: sha256 must be 64 lowercase hex digits"));
        }
        for (what, v) in [("image_id", &self.image_id), ("manifest", &self.manifest)] {
            if !is_digest(v) {
                return Err(format!("tarball {f}: {what} must be sha256:<64 hex>"));
            }
        }
        Ok(())
    }

    /// Whether `id` (what `docker image inspect` reports) is this tarball's image, on
    /// either kind of image store.
    pub fn accepts(&self, id: &str) -> bool {
        id == self.image_id || id == self.manifest
    }
}

/// The local image cache: tarballs found here are used without downloading.
pub fn cache_dir(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("image-cache")
}

/// The release URL tarballs download from.
pub fn base_url() -> String {
    std::env::var(URL_ENV)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_URL.to_string())
}

/// The architecture docker runs images for (`amd64`, `arm64`): the tarball to use.
pub fn docker_arch() -> String {
    let out = Command::new("docker")
        .args(["version", "--format", "{{.Server.Arch}}"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());
    out.unwrap_or_else(|| {
        match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        }
        .to_string()
    })
}

/// Wait for `child`, saying how it is going: one redrawn line on a terminal; when stdout is
/// piped (Windows setup's window), a line every 5% (with a size) or every 10 s (without).
fn watch(child: &mut Child, label: &str, total: Option<u64>, done: &dyn Fn() -> u64) -> Result<ExitStatus, String> {
    let tty = std::io::stdout().is_terminal();
    let start = Instant::now();
    let mut last_step = None;
    loop {
        let finished = child.try_wait().map_err(|e| format!("{label}: {e}"))?;
        let secs = start.elapsed().as_secs();
        let (msg, step) = match total.filter(|t| *t > 0) {
            Some(t) => {
                let d = done().min(t);
                let pct = d * 100 / t;
                (format!("{label}: {pct:>3}% ({} of {} MiB, {secs} s)", d >> 20, t >> 20), pct / 5)
            }
            None => (format!("{label}: {secs} s"), secs / 10),
        };
        if tty {
            print!("\r{msg}   ");
            if finished.is_some() {
                println!();
            }
        } else if finished.is_none() && last_step != Some(step) {
            println!("{msg}");
            last_step = Some(step);
        }
        let _ = std::io::stdout().flush();
        if let Some(status) = finished {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn say(msg: &str) {
    println!("{msg}");
    let _ = std::io::stdout().flush();
}

fn check_sha(path: &Path, want: &str) -> Result<(), String> {
    say(&format!("checking sha256 of {}", path.file_name().unwrap_or_default().to_string_lossy()));
    let got = svelab::sha256_file(path).map_err(|e| format!("cannot hash {}: {e}", path.display()))?;
    if got != want {
        return Err(format!(
            "{} has sha256 {got}, the pin says {want}",
            path.display()
        ));
    }
    Ok(())
}

/// The verified tarball: from `cache` when it is there, else downloaded from `base_url`
/// into it (resumed, retried; a corrupt download is fetched once more from scratch).
/// A file in the cache with the wrong sha256 is an error, never replaced: someone put it
/// there.
pub fn fetch(cache: &Path, base_url: &str, t: &Tarball) -> Result<PathBuf, String> {
    t.validate()?;
    let path = cache.join(&t.file);
    if path.is_file() {
        say(&format!("using {} from {}", t.file, cache.display()));
        check_sha(&path, &t.sha256).map_err(|e| {
            format!("{e}. It is not the image this pin names: delete it to download the right one")
        })?;
        return Ok(path);
    }
    fs::create_dir_all(cache).map_err(|e| format!("cannot create {}: {e}", cache.display()))?;
    let part = cache.join(format!("{}.part", t.file));
    let url = format!("{}/{}", base_url.trim_end_matches('/'), t.file);
    let mut last = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            let _ = fs::remove_file(&part);
        }
        let mib = t.size.map(|n| format!(" ({} MiB)", (n + (1 << 19)) >> 20)).unwrap_or_default();
        say(&format!("downloading {url}{mib}"));
        let mut c = Command::new("curl");
        c.args(["-fsSL", "--retry", "5", "--retry-delay", "3", "--retry-all-errors"])
            .args(["--connect-timeout", "30", "-C", "-", "-o"])
            .arg(&part)
            .arg(&url);
        let mut child = c.spawn().map_err(|e| {
            format!("cannot run curl ({e}); install curl, or put {} in {}", t.file, cache.display())
        })?;
        let size_now = || fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let status = watch(&mut child, &format!("downloading {}", t.file), t.size, &size_now)?;
        if !status.success() {
            last = format!("download of {url} failed (curl {status})");
            continue;
        }
        match check_sha(&part, &t.sha256) {
            Ok(()) => {
                fs::rename(&part, &path)
                    .map_err(|e| format!("cannot move {} into place: {e}", part.display()))?;
                return Ok(path);
            }
            Err(e) => last = format!("downloaded file is corrupt: {e}"),
        }
    }
    let _ = fs::remove_file(&part);
    Err(format!(
        "{last}. Offline? Put {} in {} and run the install again",
        t.file,
        cache.display()
    ))
}

/// The ID docker has for `reference`, if any.
pub fn inspect_id(reference: &str) -> Option<String> {
    Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", reference])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// After `docker load`: `reference` must name the tarball's image.
pub fn check_loaded(reference: &str, t: &Tarball, got: Option<&str>) -> Result<String, String> {
    match got {
        Some(id) if t.accepts(id) => Ok(id.to_string()),
        Some(id) => Err(format!(
            "{} loaded, but {reference} is image {id}, not {} (or {}): the archive is not the \
             image this pin names",
            t.file, t.image_id, t.manifest
        )),
        None => Err(format!("{} loaded, but docker has no image {reference}", t.file)),
    }
}

/// `docker load` a verified tarball and check what `reference` now names.
pub fn load(path: &Path, reference: &str, t: &Tarball) -> Result<String, String> {
    say(&format!("loading {} into Docker (about a minute)", t.file));
    let mut child = Command::new("docker")
        .args(["load", "-q", "-i"])
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run docker load: {e}"))?;
    let status = watch(&mut child, "loading into Docker", None, &|| 0)?;
    if !status.success() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        return Err(format!("docker load {} failed: {}", path.display(), err.trim()));
    }
    check_loaded(reference, t, inspect_id(reference).as_deref())
}

#[cfg(test)]
#[path = "tests/image_tarball_tests.rs"]
mod tests;
