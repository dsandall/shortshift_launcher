//! Shared test helpers (`crate::testutil`) — test-support, not tests; lives here so
//! source files carry no inline test code.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

pub fn scratch(tag: &str) -> PathBuf {
    // Once per test process: sweep siblings leaked by DEAD prior runs (same-pid dirs are
    // refreshed below; live-pid dirs belong to a concurrent cargo test and are left
    // alone). Without this every test run leaves its dirs in /tmp forever.
    static SWEEP: std::sync::Once = std::sync::Once::new();
    SWEEP.call_once(|| {
        let me = std::process::id().to_string();
        let Ok(rd) = fs::read_dir(env::temp_dir()) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("shortshift-test-") else {
                continue;
            };
            let pid = rest.split('-').next().unwrap_or("");
            let alive = pid == me || Path::new(&format!("/proc/{pid}")).exists();
            if !alive {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    });
    let dir = env::temp_dir().join(format!("shortshift-test-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").output().is_ok()
}

pub fn git(args: &[&str], cwd: &Path) {
    let ok = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "git {args:?} failed");
}
