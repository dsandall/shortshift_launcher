//! machine — the hardware/software listing stamped on every runtime row.
//!
//! A stamp, never identity: runtimes from different machines stay comparable only by
//! filtering on this listing. The toolchain side (nextpnr sha, image id, chipdb) is already
//! in each build's toolchain identity, so this covers the machine and OS only. No hostname:
//! vaults get shared. Every field is best-effort and `null` when unknown.

use serde_json::{Value, json};
use std::process::Command;

pub(crate) fn machine_profile() -> Value {
    let kernel = run(&["uname", "-r"]);
    let (cpu, mem_bytes, distro) = match std::env::consts::OS {
        "linux" => (
            read("/proc/cpuinfo").and_then(|s| cpuinfo_model(&s)),
            read("/proc/meminfo").and_then(|s| meminfo_total_bytes(&s)),
            read("/etc/os-release").and_then(|s| os_release_pretty(&s)),
        ),
        "macos" => (
            run(&["sysctl", "-n", "machdep.cpu.brand_string"]),
            run(&["sysctl", "-n", "hw.memsize"]).and_then(|s| s.parse().ok()),
            run(&["sw_vers", "-productVersion"]).map(|v| format!("macOS {v}")),
        ),
        _ => (None, None, None),
    };
    json!({
        "schema": 1,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "distro": distro,
        "wsl": kernel.as_deref().map(is_wsl_kernel),
        "kernel": kernel,
        "cpu": cpu,
        "logical_cpus": std::thread::available_parallelism().ok().map(|n| n.get()),
        "mem_bytes": mem_bytes,
    })
}

pub(crate) fn cpuinfo_model(cpuinfo: &str) -> Option<String> {
    cpuinfo.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        matches!(k.trim(), "model name" | "Model" | "cpu model")
            .then(|| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

pub(crate) fn meminfo_total_bytes(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

pub(crate) fn os_release_pretty(os_release: &str) -> Option<String> {
    let v = os_release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
    Some(v.trim_matches('"').to_string()).filter(|v| !v.is_empty())
}

pub(crate) fn is_wsl_kernel(kernel: &str) -> bool {
    kernel.to_ascii_lowercase().contains("microsoft")
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn run(argv: &[&str]) -> Option<String> {
    let out = Command::new(argv[0]).args(&argv[1..]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
#[path = "../tests/vault_machine_tests.rs"]
mod tests;
