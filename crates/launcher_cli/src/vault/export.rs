//! `vault export` — the vault's authoritative row projection.
//!
//! Row identity (attribution, latest-run-wins, flow labels, floorplan keys) is held
//! authoritatively by the engine at build time, so viewers must not re-derive it from
//! path hints. This command emits the read model straight from the records: design →
//! params → flow → floorplan-as-received (content key + recorded path) → latest run +
//! oracle + pinned shape. Tree-NOW facts (is this key still some file's
//! current content; toolchain currency against the working tree) deliberately stay
//! viewer-side — the manifest states what the engine DID, never what the tree looks
//! like today.
//!
//! Read-only over the existing record surface — no new write path.

use serde_json::{Value, json};
use std::path::Path;

use super::store::Vault;

/// The stats pages' flow vocabulary, from RECORDED facts only. None = a build the
/// vocabulary cannot name (e.g. openxc7) — exported with `flow: null`, counted by the
/// viewer's legend, never dropped.
fn flow_of(toolchain: Option<&str>, options: &Value) -> Option<&'static str> {
    match toolchain {
        Some("vivado") => Some("vivado"),
        Some("opensstore") => match options.get("mode").and_then(Value::as_str) {
            Some("monolithic") => Some("opensstore-mono"),
            Some("mono-fp") => Some("mono-fp"),
            Some("gens-only") => Some("gens"),
            Some("bind-only") => match options.get("bind_style").and_then(Value::as_str) {
                Some("placement-only") => Some("split"),
                Some("routing-reuse") => Some("split-reuse"),
                Some("fuzzy-routing") => Some("split-reuse-fuzzy"),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Runtime records, oldest → newest, including numeric same-ms collision suffixes.
fn runtime_paths(bdir: &Path) -> Vec<std::path::PathBuf> {
    Vault::runtime_paths(bdir)
}

/// Latest reading per oracle key file: {oracle_key, readings, latest}.
fn oracle_rows(bdir: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let files = Vault::json_paths(&bdir.join("oracle"));
    for f in files {
        let Some(Value::Array(hist)) = read_json(&f) else {
            continue;
        };
        let key = f.file_stem().map(|s| s.to_string_lossy().into_owned());
        out.push(json!({
            "oracle_key": key,
            "readings": hist.len(),
            "latest": hist.last().cloned(),
        }));
    }
    out
}

/// The recorded floorplan_path of the newest runtime record that carries one —
/// display metadata (the KEY in options is the identity).
fn recorded_fp_path(bdir: &Path) -> Option<String> {
    for p in runtime_paths(bdir).into_iter().rev() {
        if let Some(fp) = read_json(&p).and_then(|r| {
            r.get("floorplan_path")
                .and_then(Value::as_str)
                .map(String::from)
        }) {
            return Some(fp);
        }
    }
    None
}

/// The region names of the bind's own pinned floorplan (artifacts/<package>/
/// floorplan.resolved.json) — the engine-recorded shape evidence viewers use for
/// axis scoping. None when nothing is pinned.
fn pinned_regions(ddir: &Path, latest_run: Option<&Value>) -> Option<Vec<String>> {
    let pkg = latest_run?.get("artifact_package")?.as_str()?;
    let fp = read_json(
        &ddir
            .join("artifacts")
            .join(pkg)
            .join("floorplan.resolved.json"),
    )?;
    let mut names: Vec<String> = fp
        .get("gen_regions")?
        .as_object()?
        .keys()
        .cloned()
        .collect();
    names.sort();
    Some(names)
}

/// The full manifest of one example's vault.
pub fn manifest(project: &Path) -> Result<Value, String> {
    let vault = Vault::of(project);
    let example = project
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut by_design: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (ldid, bid) in vault.list() {
        by_design.entry(ldid).or_default().push(bid);
    }
    let mut designs = Vec::new();
    for (ldid, bids) in by_design {
        let ddir = vault.design_dir(&ldid);
        let params = read_json(&ddir.join("params.json"))
            .and_then(|v| v.get("params").cloned())
            .unwrap_or(json!({}));
        let mut builds = Vec::new();
        for bid in bids {
            let bdir = vault.build_dir(&ldid, &bid);
            let Some(b) = read_json(&bdir.join("build.json")) else {
                continue; // unreadable build.json: nothing recorded to state
            };
            let options = b.get("options").cloned().unwrap_or(json!({}));
            let toolchain = b.get("toolchain").and_then(Value::as_str);
            let flow = flow_of(toolchain, &options);
            let runtimes = runtime_paths(&bdir);
            let latest_run = runtimes.last().and_then(|p| read_json(p));
            let floorplan = options
                .get("floorplan")
                .and_then(Value::as_str)
                .map(|key| json!({"content_key": key, "recorded_path": recorded_fp_path(&bdir)}));
            builds.push(json!({
                "build_id": bid,
                "toolchain": toolchain,
                "toolchain_runtime_config_id": b.get("toolchain_runtime_config_id"),
                "options": options,
                "flow": flow,
                "floorplan": floorplan,
                "runs": runtimes.len(),
                "latest_run": latest_run,
                "pinned_regions": pinned_regions(&ddir, latest_run.as_ref()),
                "oracle": oracle_rows(&bdir),
            }));
        }
        designs.push(json!({
            "logical_design_id": ldid,
            "design": read_json(&ddir.join("design.json")),
            "params": params,
            "builds": builds,
        }));
    }
    Ok(json!({"schema": 1, "example": example, "designs": designs}))
}

pub fn run(project: &Path) -> Result<(), String> {
    let m = manifest(project)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&m).expect("manifest serializes")
    );
    Ok(())
}

#[cfg(test)]
#[path = "../tests/vault_export_tests.rs"]
mod tests;
