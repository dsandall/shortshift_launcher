//! store_cache — what the project's `.sstore` is allowed to serve to the next build.
//!
//! This module names the three states, performs the wipe itself, and hands the caller a
//! label to stamp on the runtime record — so a row asserting "cold" has a witness rather
//! than depending on run order.
//!
//! **Not key material.** Cache state does not enter `build_id`: cold and warm produce the
//! same artifact from the same option point, and keying on it would fork one build point
//! into two and make the pair uncomparable — the very comparison the vault measures.
//! It rides the runtime record as provenance, beside `outcome` and `build_slots`.

use clap::ValueEnum;
use std::path::Path;

/// The action namespaces cleared for [`CacheMode::Glue`]: the "glue edited" user profile
/// — frontend + glue re-derive, the gen store keeps serving cached
/// partitions, so FRONT/TECHMAP_GLUE/THAW/FUSE all run over frozen gens.
const GLUE_NAMESPACES: &[&str] = &["frontend", "glue-synth"];

/// Survives [`CacheMode::None`]. `oracle` memoizes Vivado STA READINGS — measurement
/// data, not build cache. A cold *build* that also threw away hours of oracle results
/// would be a data loss dressed up as a cache policy.
const COLD_KEEPS: &[&str] = &["oracle"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CacheMode {
    /// Serve everything that hits. The default, and the fast-iterate profile.
    Full,
    /// Keep the gen store, re-derive frontend + glue.
    Glue,
    /// Cold: nothing but oracle readings survives.
    None,
}

impl CacheMode {
    /// The label stamped on the runtime record. Byte-stable — consumers group rows by it.
    pub const fn as_str(self) -> &'static str {
        match self {
            CacheMode::Full => "full",
            CacheMode::Glue => "glue",
            CacheMode::None => "none",
        }
    }

    /// Clear what this mode disallows, returning the `.sstore`-relative entries removed.
    ///
    /// A failed removal is a HARD error, never best-effort: the build that follows would
    /// hit a cache the mode says is gone, and the row would then claim a coldness it never
    /// had. An absent `.sstore` is not that failure — there is nothing to serve, which is
    /// what every mode asked for.
    pub fn apply(self, project: &Path) -> Result<Vec<String>, String> {
        let store = project.join(".sstore");
        if self == CacheMode::Full || !store.is_dir() {
            return Ok(Vec::new());
        }
        let mut cleared = Vec::new();
        let mut remove = |path: &Path, label: String| -> Result<(), String> {
            if !path.exists() {
                return Ok(());
            }
            let r = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            r.map_err(|e| format!("cannot clear {}: {e}", path.display()))?;
            cleared.push(label);
            Ok(())
        };

        match self {
            CacheMode::Full => unreachable!("returned above"),
            CacheMode::Glue => {
                for ns in GLUE_NAMESPACES {
                    remove(&store.join("actions").join(ns), format!("actions/{ns}"))?;
                }
            }
            CacheMode::None => {
                // Enumerated rather than `rm -rf .sstore`, so COLD_KEEPS is honoured and
                // so a future namespace is cleared by default (opt OUT of the wipe, never
                // in: a cache we forgot to list would silently make "cold" a lie).
                for entry in
                    std::fs::read_dir(&store).map_err(|e| format!("{}: {e}", store.display()))?
                {
                    let entry = entry.map_err(|e| format!("{}: {e}", store.display()))?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name == "actions" {
                        continue;
                    }
                    remove(&entry.path(), name)?;
                }
                let actions = store.join("actions");
                if actions.is_dir() {
                    for entry in std::fs::read_dir(&actions)
                        .map_err(|e| format!("{}: {e}", actions.display()))?
                    {
                        let entry = entry.map_err(|e| format!("{}: {e}", actions.display()))?;
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if COLD_KEEPS.contains(&name.as_str()) {
                            continue;
                        }
                        remove(&entry.path(), format!("actions/{name}"))?;
                    }
                }
            }
        }
        cleared.sort();
        Ok(cleared)
    }
}

/// The launcher's own build knobs, for `options-schema` — the contract table describes the
/// ENGINE's `SPLIT_*` envs, and cache mode is neither an env nor engine-side.
pub fn describe() -> serde_json::Value {
    serde_json::json!({
        "name": "cache",
        "flag": "--cache",
        "keyed": "recorded",
        "kind": {"enum": {
            "values": CacheMode::value_variants().iter().map(|m| m.as_str()).collect::<Vec<_>>(),
            "default": CacheMode::Full.as_str(),
        }},
        "doc": "what .sstore may serve this build: full = every hit, glue = keep the gen \
                store and re-derive frontend + glue, none = cold (oracle readings survive). \
                Recorded on the runtime row, never part of the build id.",
    })
}

#[cfg(test)]
#[path = "tests/store_cache_tests.rs"]
mod tests;
