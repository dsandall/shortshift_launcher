//! adapter — the launcher's side of the adapter protocol.
//! A toolchain that records into the vault answers `vault describe` and `vault point`;
//! the launcher hashes and stores the answers. opensstore answers through its host
//! `sstore`; nothing here knows its option point, knobs or output layout.

use crate::ShortshiftHome;
use crate::toolchain_stubs::Toolchains;
use crate::vault::model::ToolchainRuntimeConfig;
use shortshift_contract::adapter::{Describe, PointRecord, SCHEMA};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where a source checkout keeps the host nextpnr and the chipdbs (`<device>.bin`) the
/// identity hashes.
const NEXTPNR: &str = "modules/opensstore/nextpnr-xilinx/build/nextpnr-xilinx";
const CHIPDB_DIR: &str = "modules/opensstore/build/chipdb";

fn run(sstore: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let out = Command::new(sstore)
        .arg("vault")
        .args(args)
        .output()
        .map_err(|e| format!("cannot spawn {} vault: {e}", sstore.display()))?;
    if !out.status.success() {
        return Err(format!(
            "sstore vault {} failed: {}",
            args.first().map(String::as_str).unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

fn check_schema(schema: u32) -> Result<(), String> {
    if schema != SCHEMA {
        return Err(format!(
            "the toolchain speaks adapter schema {schema}, this launcher {SCHEMA} — \
             upgrade whichever is older"
        ));
    }
    Ok(())
}

/// `vault describe` from opensstore's host sstore.
pub fn describe(home: &ShortshiftHome) -> Result<Describe, String> {
    let sstore = super::auto::sstore_bin(home)?;
    let d: Describe = serde_json::from_slice(&run(&sstore, &["describe".into()])?)
        .map_err(|e| format!("sstore vault describe emitted an unexpected shape: {e}"))?;
    check_schema(d.schema)?;
    Ok(d)
}

/// One `vault point` request. The call inherits this process's environment, which is what
/// the build it records saw (a named `point` adds that point's own environment).
pub struct PointQuery<'a> {
    pub flow: &'a str,
    /// The design's part (selects the chipdb package the identity hashes).
    pub part: &'a str,
    pub project: &'a Path,
    pub top: &'a str,
    pub floorplan: Option<&'a Path>,
    pub fp_scope: Option<&'a str>,
    pub point: Option<&'a str>,
    pub knobs: &'a BTreeMap<String, String>,
    pub attest: bool,
}

/// The identity inputs the launcher configured: the image ID always, plus the image's
/// identity.json for an image install or the checkout's nextpnr and chipdb.
fn identity_args(home: &ShortshiftHome, part: &str) -> Result<Vec<String>, String> {
    if let Some(img) = crate::images::installed(home, Toolchains::Opensstore)? {
        let identity = home.state_dir(Toolchains::Opensstore).join("identity.json");
        // the chipdb is a package, not part of the image: hash the one the build used
        let engine = crate::opensstore_driver::Engine::installed(home)?;
        let (dir, _) = crate::chipdb::require_in(home, part, engine.family())?;
        return Ok(vec![
            "--image-id".into(),
            img.image_id,
            "--image-identity".into(),
            identity.display().to_string(),
            "--chipdb".into(),
            dir.join(engine.chipdb_file(part)).display().to_string(),
        ]);
    }
    let image_id = super::collect::docker_image_id(&crate::images::svelab_image(home))?;
    let at = |rel: &str| -> PathBuf { home.root.join(rel) };
    Ok(vec![
        "--image-id".into(),
        image_id,
        "--nextpnr".into(),
        at(NEXTPNR).display().to_string(),
        "--chipdb".into(),
        at(CHIPDB_DIR)
            .join(format!("{}.bin", crate::chipdb::device(part)))
            .display()
            .to_string(),
    ])
}

/// `vault point` from opensstore's host sstore.
pub fn point(home: &ShortshiftHome, q: &PointQuery) -> Result<PointRecord, String> {
    let sstore = super::auto::sstore_bin(home)?;
    let mut args: Vec<String> = vec![
        "point".into(),
        "--flow".into(),
        q.flow.into(),
        "--project".into(),
        q.project.display().to_string(),
        "--top".into(),
        q.top.into(),
    ];
    if let Some(f) = q.floorplan {
        args.extend(["--floorplan".into(), f.display().to_string()]);
    }
    if let Some(s) = q.fp_scope {
        args.extend(["--fp-scope".into(), s.into()]);
    }
    if let Some(p) = q.point {
        args.extend(["--point".into(), p.into()]);
    }
    for (k, v) in q.knobs {
        args.extend(["--knob".into(), format!("{k}={v}")]);
    }
    if q.attest {
        args.push("--attest".into());
    }
    args.extend(identity_args(home, q.part)?);
    let r: PointRecord = serde_json::from_slice(&run(&sstore, &args)?)
        .map_err(|e| format!("sstore vault point emitted an unexpected shape: {e}"))?;
    check_schema(r.schema)?;
    Ok(r)
}

/// The runtime config the vault hashes, from a point record.
pub fn runtime_config(r: &PointRecord) -> ToolchainRuntimeConfig {
    ToolchainRuntimeConfig::Adapter {
        toolchain: r.toolchain.clone(),
        fields: r.runtime_config.clone(),
    }
}

/// Check a build's option point before any tool runs (mono-fp: its scope and the
/// confine_rest knob in the environment). A bad spelling fails here, not mid-build.
pub fn precheck(
    home: &ShortshiftHome,
    project: &Path,
    flow: &str,
    decl: &crate::design_decl::DesignDecl,
    floorplan: Option<&str>,
    fp_scope: Option<&str>,
) -> Result<(), String> {
    if flow != "mono-fp" {
        return Ok(());
    }
    let fp = match floorplan {
        Some(f) => PathBuf::from(f),
        None => super::auto::plan_default_floorplan(project, decl.plan.as_deref())?,
    };
    let no_knobs = BTreeMap::new();
    point(
        home,
        &PointQuery {
            flow,
            part: &decl.part,
            project,
            top: &decl.top,
            floorplan: Some(&fp),
            fp_scope,
            point: None,
            knobs: &no_knobs,
            attest: false,
        },
    )
    .map(|_| ())
}

#[cfg(test)]
#[path = "../tests/vault_adapter_tests.rs"]
mod tests;
