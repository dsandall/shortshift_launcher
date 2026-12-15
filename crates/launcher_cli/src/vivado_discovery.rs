//! Read-only, filesystem-only Vivado discovery, shared with the Windows host.
//! Never launches Vivado, a shell, an installer, or a downloader. Versions are inferred
//! from installation directories (after resolving symlinks); unversioned custom paths
//! report "unknown" rather than inventing a version or starting a licensed tool.
//!
//! Layouts: the legacy Vivado/<version>/bin layout and, since 2025.1,
//! <version>/Vivado/bin (AMD support article 000037996, "2025.1 Vivado - Change
//! in the installation directory"). Root locations are search hints, not requirements.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub version: String,
    pub path: PathBuf,
    /// Windows Vivado is not callable by the WSL build backend until a shim exists.
    pub usable_from_builds: bool,
}

pub fn status(found: Option<&Detected>) -> String {
    match found {
        Some(v) => format!("detected {} (not installed by shortshift)", v.version),
        None => "not found · get it from AMD".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Linux,
    Windows,
}

/// Explicit inputs let tests use fake directory trees without mutating process env.
#[derive(Debug)]
pub struct Search {
    pub host: Host,
    pub override_path: Option<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
    /// Vendor roots, e.g. /tools/Xilinx or C:\AMD. Both layouts are scanned.
    pub roots: Vec<PathBuf>,
}

impl Search {
    pub fn linux() -> Self {
        let mut roots = vec![PathBuf::from("/tools/Xilinx"), PathBuf::from("/opt/Xilinx")];
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Xilinx"));
        }
        Self {
            host: Host::Linux,
            override_path: std::env::var_os("VIVADO_BIN").map(PathBuf::from),
            path_dirs: std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
            roots,
        }
    }

    /// A valid explicit override wins, even if older. Otherwise newest version wins
    /// across PATH and conventional roots. Invalid overrides fall back to discovery.
    /// Unknown versions sort last; ties preserve PATH/root order.
    pub fn discover(&self) -> Vec<Detected> {
        let mut candidates = Vec::new();
        let executable = match self.host {
            Host::Linux => "vivado",
            Host::Windows => "vivado.bat",
        };
        for dir in &self.path_dirs {
            candidates.push(dir.join(executable));
        }
        for root in &self.roots {
            for dir in children(&root.join("Vivado")) {
                candidates.push(dir.join("bin").join(executable));
            }
            for dir in children(root) {
                candidates.push(dir.join("Vivado/bin").join(executable));
            }
        }
        let mut found: Vec<_> = candidates.iter().filter_map(|p| self.inspect(p)).collect();
        found.sort_by(|a, b| version_key(&b.version).cmp(&version_key(&a.version)));
        if let Some(v) = self.override_path.as_deref().and_then(|p| self.inspect(p)) {
            found.insert(0, v);
        }
        let mut seen = std::collections::BTreeSet::new();
        found.retain(|v| seen.insert(v.path.clone()));
        found
    }

    fn inspect(&self, path: &Path) -> Option<Detected> {
        if !path.is_file() {
            return None;
        }
        #[cfg(unix)]
        if self.host == Host::Linux {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(path).ok()?.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
        let path = path.canonicalize().ok()?;
        let version = path
            .ancestors()
            .skip(1)
            .filter_map(|p| p.file_name()?.to_str())
            .find(|s| !version_key(s).is_empty())
            .unwrap_or("unknown")
            .to_owned();
        Some(Detected {
            version,
            path,
            usable_from_builds: self.host == Host::Linux,
        })
    }
}

fn children(root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    paths.sort();
    paths
}

fn version_key(version: &str) -> Vec<u32> {
    let parts: Option<Vec<u32>> = version
        .split('.')
        .map(|p| {
            if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) {
                None
            } else {
                p.parse().ok()
            }
        })
        .collect();
    match parts {
        Some(p) if p.len() >= 2 && (2000..2100).contains(&p[0]) => p,
        _ => vec![],
    }
}

#[cfg(test)]
#[path = "tests/vivado_discovery_tests.rs"]
mod tests;
