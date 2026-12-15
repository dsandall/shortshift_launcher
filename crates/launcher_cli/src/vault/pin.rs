//! pin — the vault HOLDS ON to the artifacts its rows cite. `.sstore` is wiped per
//! sweep target and `build/` per run, so every recorded bind hardlinks its store
//! packages into
//!
//!   .vault/<logical_design_id>/artifacts/        — a pinned SLICE of the store,
//!       actions/bind/<key>/                        mirroring `.sstore` layout exactly,
//!       actions/bind-failures/<key>/<epoch_ms>/    so any store-aware consumer can read
//!       <spec_address>/<impl_id>/                  it (gen obits for render bel-sets)
//!
//! and the runtime row carries `artifact_package` / `artifact_failures` (paths relative
//! to that artifacts dir). Hardlinks: `.vault` and `.sstore` share a filesystem, so the
//! pin is near-zero disk while the store lives, and keeps the inodes alive when the
//! store is wiped (copy fallback if the link fails). Pins are idempotent — packages are
//! immutable (content/input-keyed), so an existing destination is left untouched.
//!
//! PROVENANCE RULE: the gen obits pinned are the ones named by the PINNED PACKAGE's own
//! bind_stats `gen_selection` — never the live `build/sstore_selections.json`, which can
//! be stale from an earlier run with a different floorplan/params (a different ldid).

use serde_json::Value;
use std::path::{Path, PathBuf};

/// What one pin pass preserved (paths relative to `.vault/<ldid>/artifacts/`).
#[derive(Debug, Default)]
pub struct PinOutcome {
    pub package: Option<String>,
    pub failures: Vec<String>,
    pub gens_pinned: u32,
}

/// Hardlink-or-copy `src` recursively to `dst`, atomically (tmp + rename). An existing
/// `dst` is left untouched (immutable-package idempotence). Returns whether THIS call
/// created the pin.
fn link_tree(src: &Path, dst: &Path) -> Result<bool, String> {
    if dst.is_dir() {
        return Ok(false);
    }
    let parent = dst
        .parent()
        .ok_or_else(|| format!("{} has no parent", dst.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = parent.join(format!(
        ".{}.pin.tmp",
        dst.file_name().unwrap_or_default().to_string_lossy()
    ));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    link_into(src, &tmp)?;
    match std::fs::rename(&tmp, dst) {
        Ok(()) => Ok(true),
        Err(_) if dst.is_dir() => {
            // lost a race to an identical pin (same immutable source) — theirs is fine
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(false)
        }
        Err(e) => Err(format!("pin rename {}: {e}", dst.display())),
    }
}

fn link_into(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (s, d) = (entry.path(), dst.join(entry.file_name()));
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            link_into(&s, &d)?;
        } else if std::fs::hard_link(&s, &d).is_err() {
            // cross-device or store-side CAS quirk — fall back to a real copy
            std::fs::copy(&s, &d).map_err(|e| format!("pin copy {}: {e}", s.display()))?;
        }
    }
    Ok(())
}

/// Pin everything the store holds for one bind key into the vault's artifacts slice:
/// the success package (if published), every failure record under the key, and the gen
/// obits the pinned bind_stats names. Best-effort surface — the caller warns on Err and
/// never fails the build; MISSING sources are skipped silently only when nothing at all
/// exists for the key (that is an error: a recorded bind with zero artifacts is the
/// exact hole this module closes).
pub fn pin_bind_artifacts(
    project: &Path,
    artifacts_dir: &Path,
    bind_key: &str,
) -> Result<PinOutcome, String> {
    let store = project.join(".sstore");
    let mut out = PinOutcome::default();

    let pkg_rel = format!("actions/bind/{bind_key}");
    let pkg_src = store.join(&pkg_rel);
    if pkg_src.join("manifest.json").is_file() {
        link_tree(&pkg_src, &artifacts_dir.join(&pkg_rel))?;
        out.package = Some(pkg_rel.clone());
    }

    let fail_ns = store.join("actions").join("bind-failures").join(bind_key);
    if let Ok(rd) = std::fs::read_dir(&fail_ns) {
        let mut epochs: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().join("manifest.json").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        epochs.sort();
        for ep in epochs {
            let rel = format!("actions/bind-failures/{bind_key}/{ep}");
            link_tree(&store.join(&rel), &artifacts_dir.join(&rel))?;
            out.failures.push(rel);
        }
    }

    if out.package.is_none() && out.failures.is_empty() {
        return Err(format!(
            "store holds no package AND no failure record for bind key {}… — nothing to pin \
             (pre-amendment engine, or a run that died before publishing)",
            &bind_key[..16.min(bind_key.len())]
        ));
    }

    // Gen obits: from the PINNED bind_stats (success package preferred, else the newest
    // failure record) — self-consistent with the artifacts pinned above by construction.
    let stats_path = out
        .package
        .as_ref()
        .map(|r| artifacts_dir.join(r).join("bind_stats.json"))
        .or_else(|| {
            out.failures
                .last()
                .map(|r| artifacts_dir.join(r).join("bind_stats.json"))
        })
        .filter(|p| p.is_file());
    if let Some(sp) = stats_path {
        let stats: Value = serde_json::from_slice(
            &std::fs::read(&sp).map_err(|e| format!("{}: {e}", sp.display()))?,
        )
        .map_err(|e| format!("pinned bind_stats unreadable: {e}"))?;
        if let Some(parts) = stats["gen_selection"]["partitions"].as_object() {
            for (_pid, sel) in parts {
                let (Some(spec), Some(impl_id)) =
                    (sel["spec_address"].as_str(), sel["impl_id"].as_str())
                else {
                    continue;
                };
                let rel = PathBuf::from(spec).join(impl_id);
                let src = store.join(&rel);
                if src.join("manifest.json").is_file() {
                    link_tree(&src, &artifacts_dir.join(&rel))?;
                    out.gens_pinned += 1;
                }
            }
        }
    }
    Ok(out)
}

/// Pin the build-output files a runtime row's usage numbers are derived from — a
/// Vivado `util.rpt`, a monolithic nextpnr `<top>_routed.json` — which otherwise live
/// only in the wipeable `build/` dir (the row kept a sha256 and nothing to recount
/// from). Files land under `artifacts/evidence/<slot>/<file name>` (`slot` =
/// `<build_id>/<epoch_ms>`, one per run) by hardlink-or-copy; a source the build did
/// not produce is skipped. Returns the pinned paths relative to `artifacts_dir`.
pub fn pin_build_evidence(
    project: &Path,
    artifacts_dir: &Path,
    slot: &str,
    rel_sources: &[String],
) -> Result<Vec<String>, String> {
    let mut pinned = Vec::new();
    for rel in rel_sources {
        let src = project.join(rel);
        if !src.is_file() {
            continue;
        }
        let name = src
            .file_name()
            .ok_or_else(|| format!("{rel}: no file name"))?
            .to_string_lossy()
            .into_owned();
        let dst_rel = format!("evidence/{slot}/{name}");
        let dst = artifacts_dir.join(&dst_rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if !dst.exists() && std::fs::hard_link(&src, &dst).is_err() {
            std::fs::copy(&src, &dst).map_err(|e| format!("pin copy {}: {e}", src.display()))?;
        }
        pinned.push(dst_rel);
    }
    Ok(pinned)
}

#[cfg(test)]
#[path = "../tests/vault_pin_tests.rs"]
mod tests;
