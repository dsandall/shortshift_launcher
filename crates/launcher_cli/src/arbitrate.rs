//! arbitrate — `ss build` composes the make invocation itself. The example's Makefile is
//! OUT of the loop: design facts come from `shortshift.toml [design]` (+ the prepare hook
//! for parameterized designs), the make graph comes from explicit `-f` files, and the
//! launcher is the only composition point for opensstore.
//!
//! The composer is PURE (paths in, argv out) so the exact invocation is unit-pinned;
//! execution stays with the caller.

use crate::ShortshiftHome;
use crate::design_decl::DesignDecl;
use crate::toolchain_stubs::Toolchains;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One composed make invocation.
#[derive(Debug, PartialEq)]
pub struct BuildPlan {
    /// `-f` files. Each toolchain's makefile is SELF-CONTAINED — exactly one file per
    /// flow.
    pub makefiles: Vec<PathBuf>,
    pub target: String,
    /// VAR=value assignments (the declaration translated for make).
    pub vars: Vec<(String, String)>,
}

const MODULE_GEN: &str = "modules/opensstore/split_flow/module_gen.mk";
const OPENSSTORE_MONO: &str = "modules/opensstore/split_flow/opensstore.mk";
const OPENXC7: &str = "modules/openxc7/openxc7.mk";
const VIVADO: &str = "modules/vivado/vivado.mk";

fn design_vars(decl: &DesignDecl) -> Vec<(String, String)> {
    let mut v = vec![
        ("TOP".to_string(), decl.top.clone()),
        ("DESIGN_SOURCES".to_string(), decl.sources.join(" ")),
        ("PART".to_string(), decl.part.clone()),
    ];
    if let Some(x) = &decl.xdc {
        v.push(("XDC".to_string(), x.clone()));
    }
    // monolithic yosys flows read YOSYS_EXTRA_FLAGS; the split flow's gens read
    // SPLIT_GEN_SYNTH_FLAGS (bind key + fits() material). Vivado reads neither.
    if let Some(f) = &decl.yosys_flags {
        v.push(("YOSYS_EXTRA_FLAGS".to_string(), f.clone()));
        v.push(("SPLIT_GEN_SYNTH_FLAGS".to_string(), f.clone()));
    }
    v
}

/// An explicit `--floorplan`, absolutized against the project so it resolves
/// regardless of make's cwd.
fn push_floorplan(vars: &mut Vec<(String, String)>, project: &Path, floorplan: Option<&str>) {
    if let Some(fp) = floorplan {
        vars.push((
            "FLOORPLAN_JSON".to_string(),
            project.join(fp).display().to_string(),
        ));
    }
}

/// The opensstore image mounts the home and works in the project's place inside it.
fn push_docker_mount(vars: &mut Vec<(String, String)>, root: &Path, rel: &Path) {
    vars.push((
        "OPENSSTORE_DOCKER_ROOT".to_string(),
        root.display().to_string(),
    ));
    vars.push((
        "OPENSSTORE_DOCKER_WORKDIR".to_string(),
        format!("/repo/{}", rel.display()),
    ));
}

/// Resolve a user-typed `--floorplan` path — a normal CLI path, relative to the
/// invocation cwd or absolute — to the absolute form make needs (cwd-independent). A
/// missing file is a hard error HERE: catch the typo before a build. The path is NOT key
/// material and may live anywhere: the vault keys the floorplan by its engine-computed
/// CONTENT (`bind_stats.floorplan.content_key`), so
/// the spelling and location of the file never enter the option point.
pub fn resolve_floorplan(fp: &str) -> Result<String, String> {
    let abs = std::fs::canonicalize(fp)
        .map_err(|e| format!("--floorplan {fp:?} (resolved against the invocation cwd): {e}"))?;
    Ok(abs.display().to_string())
}

/// The directory a containerized build mounts at its own path: the deepest common ancestor
/// of the project's parent and every declared source (sources may live in sibling
/// projects, e.g. `../riscv-otter/*.sv`). Paths are joined lexically against `project`.
pub fn mount_root(project: &Path, sources: &[String]) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    fn norm(p: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for c in p.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other),
            }
        }
        out
    }
    let mut root = norm(&project.join(".."));
    for s in sources {
        let src = norm(&project.join(s));
        let dir = src.parent().unwrap_or(&src).to_path_buf();
        while !dir.starts_with(&root) {
            if !root.pop() {
                break;
            }
        }
    }
    root
}

/// Compose the invocation for one (toolchain, flow) point. `flow = None` means the
/// toolchain's default. Unknown flows and missing declaration pieces are hard errors
/// naming exactly what's needed.
pub fn compose(
    home: &ShortshiftHome,
    toolchain: Toolchains,
    flow: Option<&str>,
    floorplan: Option<&str>,
    // mono-fp only: the placement scope (--fp-scope). Mandatory there, unplanned
    // anywhere else. Its confine_rest knob travels by env; the engine validates it.
    fp_scope: Option<&str>,
    project: &Path,
    decl: &DesignDecl,
) -> Result<BuildPlan, String> {
    use Toolchains::*;
    if decl.sources.is_empty() {
        return Err(
            "The project has no design sources. \
             Add source files to `[design] sources` in `shortshift.toml`."
                .to_string(),
        );
    }
    if fp_scope.is_some() && !(toolchain == Opensstore && flow == Some("mono-fp")) {
        return Err("--fp-scope is a mono-fp option (opensstore --flow mono-fp only)".into());
    }
    let mut vars = design_vars(decl);
    match toolchain {
        Opensstore => {
            // any 7-series part the legacy fork reaches; Kintex-7 waits for the
            // himbaechel rebase
            if let Some(why) = crate::part::opensstore_refusal(&decl.part) {
                return Err(why);
            }
            // opensstore is the split-flow toolchain; monolithic remains an explicit
            // comparison/debug point (`--flow mono`).
            let flow = flow.unwrap_or("bind");
            match flow {
                "bind" | "gens" => {
                    let plan = decl.plan.as_ref().ok_or(
                        "the split flow needs [design] plan in shortshift.toml (the plan \
                         names the partitions)",
                    )?;
                    vars.push(("FRONTEND_PLAN_JSON".to_string(), plan.clone()));
                    // The floorplan axis: an explicit `--floorplan` overrides the
                    // plan's `floorplan_json` default via module_gen.mk's FLOORPLAN_JSON (which
                    // feeds `sstore resolve --floorplan`). Absolutized against the project so it
                    // resolves regardless of make's cwd. gens + bind only — mono has no gens.
                    push_floorplan(&mut vars, project, floorplan);
                    Ok(BuildPlan {
                        makefiles: vec![home.root.join(MODULE_GEN)],
                        target: if flow == "bind" {
                            "opensstore-bind".into()
                        } else {
                            "opensstore-gens".into()
                        },
                        vars,
                    })
                }
                "mono" => {
                    // the whole flow inside the pinned opensstore image; the docker
                    // mounts are computed here. A project
                    // outside the home gets the recipe's default (mount the project
                    // itself); an image install drops these and mounts its own.
                    if let Ok(rel) = project.strip_prefix(&home.root) {
                        push_docker_mount(&mut vars, &home.root, rel);
                    }
                    // the mono recipe refuses without this — raw `make opensstore-docker`
                    // must not reopen a non-launcher path (opensstore is ss-exclusive)
                    vars.push(("SHORTSHIFT_ARBITRATED".to_string(), "1".to_string()));
                    Ok(BuildPlan {
                        makefiles: vec![home.root.join(OPENSSTORE_MONO)],
                        target: "opensstore-docker".into(),
                        vars,
                    })
                }
                "mono-fp" => {
                    // monolithic P&R with the floorplan applied:
                    // yosys + bitgen in the pinned image, nextpnr on the host with the
                    // pre_place_mono hook. Gens come from the plan; the glue axis is the
                    // shared confine_rest knob, which travels by env and is validated by
                    // the engine and the hook (omitted = the mono-fp default).
                    let plan = decl
                        .plan
                        .as_ref()
                        .ok_or("mono-fp derives its gens from [design] plan in shortshift.toml")?;
                    let scope = fp_scope.ok_or("mono-fp requires --fp-scope (union | per-gen)")?;
                    if !matches!(scope, "union" | "per-gen") {
                        return Err(format!("unknown --fp-scope {scope:?} (union | per-gen)"));
                    }
                    vars.push(("FRONTEND_PLAN_JSON".to_string(), plan.clone()));
                    vars.push(("MONOFP_SCOPE".to_string(), scope.to_string()));
                    push_floorplan(&mut vars, project, floorplan);
                    let rel = project.strip_prefix(&home.root).map_err(|_| {
                        format!(
                            "project {} is not under the home {}",
                            project.display(),
                            home.root.display()
                        )
                    })?;
                    push_docker_mount(&mut vars, &home.root, rel);
                    vars.push(("SHORTSHIFT_ARBITRATED".to_string(), "1".to_string()));
                    Ok(BuildPlan {
                        makefiles: vec![home.root.join(OPENSSTORE_MONO)],
                        target: "opensstore-mono-fp".into(),
                        vars,
                    })
                }
                other => Err(format!(
                    "unknown opensstore flow {other:?} (bind | mono | mono-fp | gens)"
                )),
            }
        }
        Openxc7 => match crate::chipdb::openxc7_family(flow) {
            Ok(family) => {
                let root = mount_root(project, &decl.sources);
                if root.parent().is_none() {
                    return Err(format!(
                        "sources share no directory below / with {} (the container mounts \
                         their common ancestor); keep them under one tree",
                        project.display()
                    ));
                }
                vars.push(("OPENXC7_MOUNT_ROOT".into(), root.display().to_string()));
                // the engine, and the part's chipdb package in its family, mounted over /opt/chipdb
                let (dir, _) = crate::chipdb::require_in(home, &decl.part, family)?;
                vars.push(("OPENXC7_CHIPDB_HOST".into(), dir.display().to_string()));
                match family {
                    crate::chipdb::Family::Himbaechel => {
                        vars.push(("OPENXC7_ENGINE".into(), "himbaechel".into()));
                        vars.push(("OPENXC7_DIE".into(), crate::chipdb::die(&decl.part)));
                    }
                    crate::chipdb::Family::Legacy => {
                        vars.push(("OPENXC7_ENGINE".into(), "legacy".into()))
                    }
                }
                // part-specific bitstream fixes, run on the host after bitgen
                if crate::bitfix::needed(&decl.part) {
                    let me = std::env::current_exe()
                        .map_err(|e| format!("cannot find own binary: {e}"))?;
                    vars.push((
                        "OPENXC7_BIT_FIXUP".into(),
                        format!("{} bitfix --part {}", me.display(), decl.part),
                    ));
                }
                Ok(BuildPlan {
                    makefiles: vec![home.root.join(OPENXC7)],
                    target: "openxc7-docker".into(),
                    vars,
                })
            }
            Err(e) => Err(e),
        },
        Vivado => match flow {
            None | Some("vivado") => {
                if decl.yosys_flags.is_some() {
                    eprintln!("shortshift: [yosys] flags do not apply to Vivado; ignored");
                    vars.retain(|(k, _)| k != "YOSYS_EXTRA_FLAGS" && k != "SPLIT_GEN_SYNTH_FLAGS");
                }
                Ok(BuildPlan {
                    makefiles: vec![home.root.join(VIVADO)],
                    target: "vivado".into(),
                    vars,
                })
            }
            Some(other) => Err(format!("vivado has one flow; unknown flow {other:?}")),
        },
    }
}

/// The prepare hook: run the declared generator with the resolved params, then overlay
/// `build/prepared.toml` (the generator's resolved outputs) onto the declaration.
/// Params without a declared `prepare` are a hard error — there is nothing to consume
/// them, and silently ignoring a knob would alias two different designs.
pub fn run_prepare(
    project: &Path,
    decl: &DesignDecl,
    params: &BTreeMap<String, String>,
    image: Option<&str>,
) -> Result<DesignDecl, String> {
    let prepare = decl.prepare.as_ref().ok_or_else(|| {
        format!(
            "params given ({:?}) but shortshift.toml declares no [design] prepare — \
             nothing consumes them",
            params.keys().collect::<Vec<_>>()
        )
    })?;
    let mut argv: Vec<String> = prepare.split_whitespace().map(str::to_string).collect();
    if argv.is_empty() {
        return Err("`[design] prepare` is empty in `shortshift.toml`. Set it to the command that generates the project's sources.".into());
    }
    for (k, v) in params {
        argv.push(format!("--{k}={v}"));
    }
    // With a toolchain image installed the hook runs inside it (its python3 and make),
    // so the host needs neither; a source checkout with no image runs it on the host.
    let mut cmd = match image {
        Some(img) => {
            let project = std::fs::canonicalize(project)
                .map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;
            let a = crate::run::argv(&project, img, &argv, crate::host_uid_gid().as_deref(), crate::run::Stdin::None)?;
            let mut c = std::process::Command::new("docker");
            c.args(a);
            c
        }
        None => {
            let mut c = std::process::Command::new(&argv[0]);
            c.args(&argv[1..]).current_dir(project);
            c
        }
    };
    let status = cmd
        .status()
        .map_err(|e| format!("cannot spawn prepare {prepare:?}: {e}"))?;
    if !status.success() {
        return Err(format!(
            "prepare {prepare:?} failed (rc={:?})",
            status.code()
        ));
    }
    // overlay: the generator states its resolved outputs (plan/top/sources/xdc); absent
    // keys keep the declaration's values.
    let prepared_path = project.join("build/prepared.toml");
    let text = std::fs::read_to_string(&prepared_path).map_err(|e| {
        format!(
            "prepare succeeded but wrote no {} (the contract: generators declare their \
             resolved outputs there): {e}",
            prepared_path.display()
        )
    })?;
    overlay_prepared(decl, &text, &prepared_path.display().to_string())
}

fn overlay_prepared(decl: &DesignDecl, text: &str, origin: &str) -> Result<DesignDecl, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Prepared {
        plan: Option<String>,
        top: Option<String>,
        sources: Option<Vec<String>>,
        data: Option<Vec<String>>,
        xdc: Option<String>,
    }
    let p: Prepared = toml::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
    Ok(DesignDecl {
        top: p.top.unwrap_or_else(|| decl.top.clone()),
        sources: p.sources.unwrap_or_else(|| decl.sources.clone()),
        data: p.data.unwrap_or_else(|| decl.data.clone()),
        xdc: p.xdc.or_else(|| decl.xdc.clone()),
        part: decl.part.clone(),
        plan: p.plan.or_else(|| decl.plan.clone()),
        prepare: decl.prepare.clone(),
        params: decl.params.clone(),
        yosys_flags: decl.yosys_flags.clone(),
    })
}

#[cfg(test)]
#[path = "tests/arbitrate_tests.rs"]
mod tests;
