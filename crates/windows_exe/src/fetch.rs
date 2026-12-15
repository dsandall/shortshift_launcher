//! Downloads that run beside setup: each file on its own thread with Windows' curl.exe,
//! checked against its pinned SHA-256 before anything uses it. Setup starts every download
//! at the beginning; a task waits for its file only when it needs it. A file already in
//! place with the right SHA-256 (setup run again, or resumed after the restart) is used
//! as it is.

use crate::report;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Downloads under way. The window's "Restart now" waits for them: a file cut off by the
/// restart starts over after it, which costs more than the wait.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub fn active() -> usize {
    ACTIVE.load(Ordering::Relaxed)
}
use std::time::{Duration, Instant};

/// How a download is checked.
pub enum Check {
    /// this SHA-256 (hex)
    Sha256(String),
    /// the SHA-256 the release publishes beside the file (`<url>.sha256`)
    ShaUrl(String),
    /// checked by whoever uses it (VS Code's installer: its Microsoft signature)
    Later,
}

pub struct Download {
    pub what: String,
    dest: PathBuf,
    size: Option<u64>,
    done: Mutex<Option<Result<PathBuf, String>>>,
    cv: Condvar,
}

impl Download {
    /// The checked file, once it is there.
    pub fn wait(&self) -> Result<PathBuf, String> {
        let mut g = self.done.lock().expect("download lock");
        while g.is_none() {
            g = self.cv.wait(g).expect("download lock");
        }
        g.clone().unwrap()
    }

    /// The checked file, or None when it is not there within `t`.
    pub fn wait_for(&self, t: Duration) -> Option<Result<PathBuf, String>> {
        let g = self.done.lock().expect("download lock");
        let (g, _) = self.cv.wait_timeout_while(g, t, |d| d.is_none()).expect("download lock");
        g.clone()
    }

    fn finished(&self) -> bool {
        self.done.lock().expect("download lock").is_some()
    }

    fn finish(&self, r: Result<PathBuf, String>) {
        *self.done.lock().expect("download lock") = Some(r);
        self.cv.notify_all();
    }

    /// Bytes on disk so far (the `.part` file), for the progress line.
    fn have(&self) -> u64 {
        std::fs::metadata(part(&self.dest)).map(|m| m.len()).unwrap_or(0)
    }
}

fn part(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_owned();
    p.push(".part");
    PathBuf::from(p)
}

/// curl.exe, hidden; its error text on failure.
fn curl(args: &[&str], out: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut c = Command::new("curl.exe");
    // --retry-all-errors: a connection cut mid-file (curl error 18) is retried too (with
    // `-C -` the retry continues where the file ends), and a site that answers 502 for a
    // moment (seen right after a restart) gets two minutes
    c.args(["-fsSL", "--retry", "12", "--retry-delay", "5", "--retry-max-time", "120", "--retry-all-errors", "--connect-timeout", "30"]);
    if let Some(p) = out {
        c.arg("-o").arg(p);
    }
    let o = report::hidden(&mut c)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run curl.exe: {e}"))?;
    if o.status.success() {
        Ok(o.stdout)
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

fn mib(b: u64) -> u64 {
    (b + (1 << 19)) >> 20
}

fn run(d: &Download, url: &str, check: Check) -> Result<PathBuf, String> {
    let want = match check {
        Check::Sha256(s) => Some(s),
        Check::ShaUrl(u) => {
            let t = curl(&[&u], None).map_err(|e| format!("cannot fetch {u}: {e}"))?;
            Some(crate::lifecycle::parse_sha_file(&String::from_utf8_lossy(&t)).ok_or(format!("{u} is not a sha256 file"))?)
        }
        Check::Later => None,
    };
    if let Some(w) = &want
        && d.dest.is_file()
        && svelab::sha256_file(&d.dest).is_ok_and(|g| &g == w)
    {
        say!("{} is already downloaded.", d.what);
        return Ok(d.dest.clone());
    }
    if let Some(dir) = d.dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let t0 = Instant::now();
    let p = part(&d.dest);
    // a `.part` left by a restart or a closed window is continued (`-C -`), once; when the
    // result does not check out it is downloaded again from the start
    let mut resumed = p.is_file() && want.is_some();
    say!("Downloading {} ({url}) ...", d.what);
    loop {
        if !resumed {
            let _ = std::fs::remove_file(&p);
        }
        let args: &[&str] = if resumed { &["-C", "-", url] } else { &[url] };
        let r = curl(args, Some(&p));
        let checked = match (&r, &want) {
            (Err(e), _) => Err(format!("cannot download {url}: {e}")),
            (Ok(_), Some(w)) => match svelab::sha256_file(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))? {
                g if &g == w => Ok(()),
                g => Err(format!("the downloaded {} does not match its expected SHA-256 (got {g})", d.what)),
            },
            (Ok(_), None) => Ok(()),
        };
        match checked {
            Ok(()) => break,
            Err(_) if resumed => resumed = false,
            Err(e) => {
                let _ = std::fs::remove_file(&p);
                return Err(e);
            }
        }
    }
    let _ = std::fs::remove_file(&d.dest);
    std::fs::rename(&p, &d.dest).map_err(|e| format!("cannot move {}: {e}", p.display()))?;
    let size = std::fs::metadata(&d.dest).map(|m| m.len()).unwrap_or(0);
    say!("Downloaded {} ({} MB in {} s).", d.what, mib(size), t0.elapsed().as_secs());
    Ok(d.dest.clone())
}

/// Start downloading `url` to `dest` on its own thread, once `after` returns.
pub fn start_after(
    what: &str,
    url: &str,
    dest: PathBuf,
    check: Check,
    size: Option<u64>,
    after: Option<fn()>,
) -> Arc<Download> {
    let d = Arc::new(Download {
        what: what.to_string(),
        dest,
        size,
        done: Mutex::new(None),
        cv: Condvar::new(),
    });
    let (d2, url) = (d.clone(), url.to_string());
    std::thread::spawn(move || {
        if let Some(f) = after {
            f();
        }
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        let r = run(&d2, &url, check);
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
        if let Err(e) = &r {
            say!("warning: {e}");
        }
        d2.finish(r);
    });
    d
}

/// Start downloading `url` to `dest` on its own thread.
pub fn start(what: &str, url: &str, dest: PathBuf, check: Check, size: Option<u64>) -> Arc<Download> {
    start_after(what, url, dest, check, size, None)
}

/// While any of `all` runs, a line every 10 seconds saying how far the large ones are.
pub fn watch(all: Vec<Arc<Download>>) {
    if all.is_empty() {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(10));
        let running: Vec<&Arc<Download>> = all.iter().filter(|d| !d.finished() && d.have() > 0).collect();
        if all.iter().all(|d| d.finished()) {
            return;
        }
        if running.is_empty() {
            return;
        }
        let parts: Vec<String> = running
            .iter()
            .map(|d| match d.size.filter(|s| *s > 0) {
                Some(s) => format!("{} {}%", d.what, (d.have() * 100 / s).min(99)),
                None => format!("{} {} MB", d.what, mib(d.have())),
            })
            .collect();
        say!("Downloading: {}", parts.join(", "));
    });
}
