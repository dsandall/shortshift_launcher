//! Vault storage: immutable design/build identity, append-only runtime records,
//! and merged oracle histories. Writers serialize directory updates and atomically
//! publish complete JSON. Identity conflicts are errors; oracle observations accumulate.

use crate::fs_state::{atomic_write, directory_lock};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Vault {
    root: PathBuf,
}

impl Vault {
    /// The vault of one example dir (creates nothing until a write happens).
    pub fn of(example_dir: &Path) -> Vault {
        Vault {
            root: example_dir.join(".vault"),
        }
    }

    pub fn design_dir(&self, logical_design_id: &str) -> PathBuf {
        self.root.join(logical_design_id)
    }

    /// The pinned store slice for one design (vault/pin.rs):
    /// mirrors `.sstore` layout under `.vault/<ldid>/artifacts/`.
    pub fn artifacts_dir(&self, logical_design_id: &str) -> PathBuf {
        self.design_dir(logical_design_id).join("artifacts")
    }

    pub fn build_dir(&self, logical_design_id: &str, build_id: &str) -> PathBuf {
        self.design_dir(logical_design_id)
            .join("builds")
            .join(build_id)
    }

    /// Write an identity file: absent → create; present → must be byte-identical, else a
    /// hard error naming the file (never silently overwrite recorded provenance).
    fn write_identity(path: &Path, v: &Value) -> Result<(), String> {
        let dir = path.parent().expect("identity file has a parent");
        let _lock = directory_lock(dir)?;
        let bytes = serde_json::to_vec_pretty(v).expect("Value serializes");
        let existing = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        if let Some(existing) = existing {
            if existing == bytes {
                return Ok(());
            }
            return Err(format!(
                "{} already exists with DIFFERENT content — refusing to overwrite recorded \
                 provenance (delete it only if you know why it diverged)",
                path.display()
            ));
        }
        atomic_write(path, &bytes)
    }

    pub fn record_design(&self, logical_design_id: &str, design: &Value) -> Result<(), String> {
        Self::write_identity(
            &self.design_dir(logical_design_id).join("design.json"),
            design,
        )
    }

    pub fn record_build(
        &self,
        logical_design_id: &str,
        build_id: &str,
        build: &Value,
    ) -> Result<(), String> {
        Self::write_identity(
            &self
                .build_dir(logical_design_id, build_id)
                .join("build.json"),
            build,
        )
    }

    /// Append one runtime measurement (host-stamped by the caller; measurement-host enforcement is
    /// the COLLECTOR's job — the store just refuses to clobber).
    pub fn append_runtime(
        &self,
        logical_design_id: &str,
        build_id: &str,
        epoch_ms: u128,
        record: &Value,
    ) -> Result<PathBuf, String> {
        let dir = self.build_dir(logical_design_id, build_id).join("runtime");
        let _lock = directory_lock(&dir)?;
        // epoch-ms names sort chronologically; a same-ms collision appends a counter
        // rather than ever overwriting a measurement.
        let mut path = dir.join(format!("{epoch_ms}.json"));
        let mut n = 1;
        while path.exists() {
            path = dir.join(format!("{epoch_ms}-{n}.json"));
            n += 1;
        }
        atomic_write(
            &path,
            &serde_json::to_vec_pretty(record).expect("Value serializes"),
        )?;
        Ok(path)
    }

    /// Design-config ANNOTATION (not identity): the resolved [params] the design was
    /// prepared with, written beside design.json as `params.json`. design.json stays
    /// byte-idempotent identity; this sidecar exists so viewers can label otherwise
    /// indistinguishable configs (cpu_farm n=2 vs n=4 share top/sources — the N lives
    /// inside generated RTL). One config per logical_design_id by construction, so an
    /// overwrite with different content is a contradiction worth surfacing loudly.
    pub fn record_design_params(
        &self,
        logical_design_id: &str,
        params: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), String> {
        let path = self.design_dir(logical_design_id).join("params.json");
        let _lock = directory_lock(path.parent().expect("params file has a parent"))?;
        let v = serde_json::json!({ "params": params });
        let new = serde_json::to_vec_pretty(&v).expect("Value serializes");
        let old = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        if let Some(old) = old {
            // semantic compare (annotation, not identity — formatting may differ)
            if serde_json::from_slice::<Value>(&old).ok().as_ref() == Some(&v) {
                return Ok(());
            }
            return Err(format!(
                "{} exists with DIFFERENT resolved params — one config per \
                 logical_design_id is the invariant; this is a contradiction",
                path.display()
            ));
        }
        atomic_write(&path, &new)
    }

    /// Merge reading history without losing previously recorded observations.
    pub fn record_oracle(
        &self,
        logical_design_id: &str,
        build_id: &str,
        oracle_key: &str,
        history: &[Value],
    ) -> Result<(), String> {
        let path = self
            .build_dir(logical_design_id, build_id)
            .join("oracle")
            .join(format!("{oracle_key}.json"));
        let _lock = directory_lock(path.parent().expect("oracle file has a parent"))?;
        if path.is_file() {
            let old: Vec<Value> = serde_json::from_slice(
                &std::fs::read(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
            )
            .map_err(|e| format!("{} is not a json array: {e}", path.display()))?;
            if old.len() <= history.len() && old == history[..old.len()] {
                if old.len() == history.len() {
                    return Ok(()); // identical — the memoized HIT case
                }
                // prefix-extension — fall through and write the longer history verbatim.
            } else {
                // NOT a prefix: the incoming record was rebuilt from a fresh sstore-side
                // action cache (e.g. a clean-sweep `.sstore` wipe re-measured an identical
                // artifact), so it doesn't carry the vault's accumulated readings. The
                // vault is the accumulating truth: APPEND-MERGE — keep every stored
                // reading untouched and in order, append incoming readings not already
                // present (whole-record equality). Nothing is ever rewritten or dropped;
                // a genuinely new observation lands as new evidence.
                let mut merged = old.clone();
                for r in history {
                    if !merged.contains(r) {
                        merged.push(r.clone());
                    }
                }
                if merged == old {
                    return Ok(()); // nothing new — idempotent re-measure
                }
                return atomic_write(
                    &path,
                    &serde_json::to_vec_pretty(&Value::Array(merged)).expect("Value serializes"),
                );
            }
        }
        atomic_write(
            &path,
            &serde_json::to_vec_pretty(&Value::Array(history.to_vec())).expect("Value serializes"),
        )
    }

    /// sta-fidelity verdicts for one oracle reading (`vault collect --fidelity`), beside
    /// its oracle history: `sta_fidelity/<oracle_key>.json`, an array. A new verdict
    /// appends; an identical one is a no-op. Nothing is rewritten or dropped.
    pub fn record_sta_fidelity(
        &self,
        logical_design_id: &str,
        build_id: &str,
        oracle_key: &str,
        verdict: &Value,
    ) -> Result<PathBuf, String> {
        let path = self
            .build_dir(logical_design_id, build_id)
            .join("sta_fidelity")
            .join(format!("{oracle_key}.json"));
        let _lock = directory_lock(path.parent().expect("verdict file has a parent"))?;
        let mut history: Vec<Value> = if path.is_file() {
            serde_json::from_slice(
                &std::fs::read(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
            )
            .map_err(|e| format!("{} is not a json array: {e}", path.display()))?
        } else {
            Vec::new()
        };
        if history.contains(verdict) {
            return Ok(path);
        }
        history.push(verdict.clone());
        atomic_write(
            &path,
            &serde_json::to_vec_pretty(&Value::Array(history)).expect("Value serializes"),
        )?;
        Ok(path)
    }

    /// Every (logical_design_id, build_id) pair present on disk.
    pub fn list(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let Ok(designs) = std::fs::read_dir(&self.root) else {
            return out;
        };
        for d in designs.flatten() {
            let ldid = d.file_name().to_string_lossy().into_owned();
            if let Ok(builds) = std::fs::read_dir(d.path().join("builds")) {
                for b in builds.flatten() {
                    out.push((ldid.clone(), b.file_name().to_string_lossy().into_owned()));
                }
            }
        }
        out.sort();
        out
    }

    pub fn read_json(path: &Path) -> Result<Value, String> {
        serde_json::from_slice(
            &std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?,
        )
        .map_err(|e| format!("{} is not valid json: {e}", path.display()))
    }

    /// Only published records: lock files and interrupted writes are not readings.
    pub(crate) fn json_paths(dir: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|s| s == "json"))
            .collect();
        paths.sort();
        paths
    }

    /// Numeric collision counters preserve append order (2 precedes 10).
    pub(crate) fn runtime_paths(build_dir: &Path) -> Vec<PathBuf> {
        let mut paths = Self::json_paths(&build_dir.join("runtime"));
        paths.sort_by_key(|p| {
            let stem = p.file_stem().unwrap_or_default().to_string_lossy();
            let (epoch, counter) = stem.split_once('-').unwrap_or((&stem, "0"));
            (
                epoch.parse::<u128>().unwrap_or(0),
                counter.parse::<u64>().unwrap_or(0),
            )
        });
        paths
    }
}

#[cfg(test)]
#[path = "../tests/vault_store_tests.rs"]
mod tests;
