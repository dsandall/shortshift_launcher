//! model — the vault's typed identities: the logical design, the toolchain runtime
//! config, and the build address over a toolchain's canonical option point. See mod.rs
//! for the three-level spec and the stated givens these types encode.

use serde_json::{Map, Value, json};
use std::path::Path;
use svelab::{SvelabEnv, canonical_hash, sha256_file, svelab_netlist_hash};

// ── level 1: the logical design ────────────────────────────────────────────────────────────

/// The HDL configuration: the sources slang elaborates, the data leaves that ride beside
/// them (firmware *.bin etc. — raw-byte identities, mirroring sstore's readmem leaves),
/// plus top and part. Toolchain-neutral by construction — nothing here says HOW it will
/// be built.
#[derive(Clone, Debug)]
pub struct DesignManifest {
    /// HDL source paths relative to the example dir (fed to sv-elab as given).
    pub sources: Vec<String>,
    /// (rel_path, raw sha256) of non-HDL inputs; order does not matter (the id sorts).
    pub data_leaves: Vec<(String, String)>,
    pub top: String,
    pub part: String,
    /// The declared (post-prepare) split-flow plan, project-relative — carries the
    /// plan-default floorplan pointer the collect probe keys on. None for planless designs.
    pub plan: Option<String>,
}

/// The id's PURE core, split from the elaboration so it stays hermetically testable: hash
/// the already-computed structural netlist fingerprint + the data leaves + top + part.
/// The `hasher` tag is key material (svelab::HASHER = "sv-elab") so a future fingerprint
/// tier can never silently collide with today's ids. The same leaf path with DIFFERENT
/// bytes is a contradiction, not an input, and errors (hard errors over ambiguity).
pub fn logical_design_id_from(
    netlist_sha256: &str,
    data_leaves: &[(String, String)],
    top: &str,
    part: &str,
    // sha of svelab::XILINX_STUBS when whole-design stubs were elaborated in — key
    // material because a stub edit changes what the fingerprint MEANS. None omits the
    // key entirely (absent ≠ null: stub-free ids never re-key when stubs evolve).
    xilinx_stubs_sha256: Option<&str>,
) -> Result<String, String> {
    let mut leaves = data_leaves.to_vec();
    leaves.sort();
    leaves.dedup();
    let mut map = Map::new();
    for (path, sha) in &leaves {
        if map
            .insert(path.clone(), Value::String(sha.clone()))
            .is_some()
        {
            return Err(format!(
                "design manifest lists data leaf {path} twice with different contents"
            ));
        }
    }
    let mut key = json!({
        "schema": 1,
        "kind": "logical_design",
        "hasher": svelab::HASHER,
        "netlist_sha256": netlist_sha256,
        "data_leaves": map,
        "top": top,
        "part": part,
    });
    if let (Value::Object(m), Some(sha)) = (&mut key, xilinx_stubs_sha256) {
        m.insert("xilinx_stubs_sha256".into(), Value::String(sha.into()));
    }
    Ok(canonical_hash(&key))
}

/// Compute the id for real: run sv-elab over the manifest's sources (relative to
/// `example_dir`) and feed the pure core. sv-elab failure IS the vault's failure — there
/// is deliberately no fallback tier (vault doctrine, mod.rs): an id produced any other
/// way would be a provenance lie waiting to be cached.
pub fn logical_design_id(
    env: &SvelabEnv,
    example_dir: &Path,
    m: &DesignManifest,
) -> Result<String, String> {
    let netlist = svelab_netlist_hash(env, example_dir, &m.top, &m.sources)?;
    let stubs_sha = env
        .with_xilinx_stubs
        .then(|| svelab::sha256_bytes(svelab::XILINX_STUBS.as_bytes()));
    logical_design_id_from(
        &netlist,
        &m.data_leaves,
        &m.top,
        &m.part,
        stubs_sha.as_deref(),
    )
}

/// Raw-byte identity for a data leaf (firmware *.bin etc.) — the discovery-side helper.
pub fn data_leaf_sha256(path: &Path) -> Result<String, String> {
    sha256_file(path).map_err(|e| format!("cannot hash data leaf {}: {e}", path.display()))
}

// ── level 2: the toolchain runtime config ──────────────────────────────────────────────────

/// The toolchain identity — runtime.toml's CONTRACT with paths resolved to content (see
/// mod.rs NAMING). vivado/openxc7 run under the constant-configuration assumption:
/// their identity is the version string alone, until that assumption breaks.
#[derive(Clone, Debug)]
pub enum ToolchainRuntimeConfig {
    /// A toolchain that answers the adapter protocol (opensstore): its identity fields
    /// come from `<adapter> vault point` and are hashed as `{"toolchain": name} ∪ fields`,
    /// the same canonical bytes the typed opensstore variant produced, so ids do not move.
    Adapter {
        toolchain: String,
        fields: serde_json::Map<String, Value>,
    },
    Vivado {
        version: String,
    },
    Openxc7 {
        version: String,
        /// The part's chipdb package sha256 (the image carries no chipdb since
        /// shortshift-base:2). Absent only on records from older images, whose id pinned
        /// the baked chipdbs.
        chipdb_sha256: Option<String>,
    },
}

impl ToolchainRuntimeConfig {
    fn canonical(&self) -> Value {
        match self {
            ToolchainRuntimeConfig::Adapter { toolchain, fields } => {
                let mut m = fields.clone();
                m.insert("toolchain".into(), Value::String(toolchain.clone()));
                Value::Object(m)
            }
            ToolchainRuntimeConfig::Vivado { version } => {
                json!({"toolchain": "vivado", "version": version})
            }
            ToolchainRuntimeConfig::Openxc7 { version, chipdb_sha256 } => {
                let mut v = json!({"toolchain": "openxc7", "version": version});
                if let Some(sha) = chipdb_sha256 {
                    v["chipdb_sha256"] = json!(sha);
                }
                v
            }
        }
    }
}

pub fn toolchain_runtime_config_id(c: &ToolchainRuntimeConfig) -> String {
    canonical_hash(&json!({
        "schema": 1,
        "kind": "toolchain_runtime_config",
        "config": c.canonical(),
    }))
}

// An option point is the toolchain's own canonical JSON. opensstore's (`OpensstoreOptions`
// in its contract crate) reaches the vault through `sstore vault point`; the launcher only
// hashes it.

// ── level 2's address: the build ───────────────────────────────────────────────────────────

/// hash{logical_design_id, toolchain_runtime_config_id, canonical options}. `options` is
/// the toolchain's canonical option point — opensstore's tree, or an empty object for
/// toolchains with no options (vivado/openxc7 under the constant-config assumption).
pub fn build_id(
    logical_design_id: &str,
    toolchain_runtime_config_id: &str,
    options: &Value,
) -> String {
    canonical_hash(&json!({
        "schema": 1,
        "kind": "build",
        "logical_design_id": logical_design_id,
        "toolchain_runtime_config_id": toolchain_runtime_config_id,
        "options": options,
    }))
}

/// One build attempt's outcome. NOT key material — a failed and a succeeded attempt
/// share the build point; it rides each runtime record so "attempted and failed" is
/// visibly distinct from "not attempted" in the vault table.
/// Engine failures (nextpnr et al.) are DATA — pass/fail is a measured axis;
/// orchestration failures still record nothing (they are bugs, not results).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Ok,
    Failed { rc: Option<i32> },
}

impl RunOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunOutcome::Ok => "ok",
            RunOutcome::Failed { .. } => "failed",
        }
    }
    pub fn is_ok(&self) -> bool {
        matches!(self, RunOutcome::Ok)
    }
}

#[cfg(test)]
#[path = "../tests/vault_model_tests.rs"]
mod tests;
