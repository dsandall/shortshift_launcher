//! auto — every `ss build` records runtime into the vault. The arbitrated build path
//! spawns-and-waits instead of exec'ing, then calls [`record_ss_build`] with the RESOLVED
//! declaration (post-prepare, so `--param` variants land under their own logical design).
//!
//! Every row carries the machine's hardware/software listing. A recording ERROR is a hard
//! error: a silently missing row is a metric that lies by omission.

use crate::ShortshiftHome;
use crate::design_decl::DesignDecl;
use crate::store_cache::CacheMode;
use crate::toolchain_stubs::Toolchains;
use crate::vault::model::*;
use crate::vault::store::Vault;
use shortshift_contract::adapter::PointRecord;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

use super::collect::{docker_image_id, epoch_ms};

/// The repo's one sstore binary location (dev layout). Shared by the collect sweep and
/// the failed-run recorder — both key floorplans through the engine, never themselves.
pub(crate) fn sstore_bin(home: &ShortshiftHome) -> Result<std::path::PathBuf, String> {
    let sstore = home
        .root
        .join("modules/opensstore/target/release/sstore");
    if !sstore.is_file() && crate::images::installed(home, Toolchains::Opensstore)?.is_some() {
        let host = crate::images::host_workspace(home).join("bin/sstore-host");
        return if host.is_file() {
            Ok(host)
        } else {
            Err(format!(
                "no host sstore at {} — vault collect and the oracle need a Linux host \
                 (reinstall opensstore there to unpack it)",
                host.display()
            ))
        };
    }
    if !sstore.is_file() {
        return Err(format!(
            "no sstore at {} — build it first",
            sstore.display()
        ));
    }
    Ok(sstore)
}

/// The plan-default floorplan, resolved by the ONE rule: the plan's `floorplan_json`
/// pointer is PLAN-DIR-relative. No plan or no pointer = hard error — the
/// floorplan axis must never be guessed.
pub(crate) fn plan_default_floorplan(
    project: &Path,
    plan_rel: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let plan_rel = plan_rel.ok_or("project declares no plan — the opensstore flows need one")?;
    let plan_path = project.join(plan_rel);
    let plan = Vault::read_json(&plan_path)?;
    let fp = plan
        .get("floorplan_json")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{} sets no floorplan_json", plan_path.display()))?;
    Ok(plan_path.parent().expect("plan has a parent").join(fp))
}

/// The driver-declared concurrent build slots (SHORTSHIFT_BUILD_SLOTS), when >1 — the
/// co-load honesty stamp EVERY runtime writer must apply (auto rows AND collect's own
/// rows): a runtime measured under contention stays distinguishable.
pub(crate) fn declared_build_slots() -> Option<u32> {
    std::env::var("SHORTSHIFT_BUILD_SLOTS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v > 1)
}

/// The option point a build records: the toolchain's own options plus `[yosys] flags` for
/// the flows that run yosys. The key is absent when no flags are declared, so existing
/// build ids never re-key; Vivado runs no yosys and never carries it.
pub(crate) fn option_point(options: Value, toolchain: Toolchains, yosys_flags: Option<&str>) -> Value {
    match (yosys_flags, toolchain) {
        (Some(f), Toolchains::Opensstore | Toolchains::Openxc7) => {
            let mut o = match options {
                Value::Object(m) => m,
                Value::Null => serde_json::Map::new(),
                other => return json!({ "options": other, "yosys_flags": f }),
            };
            o.insert("yosys_flags".into(), Value::String(f.to_string()));
            Value::Object(o)
        }
        _ => options,
    }
}

/// openxc7's identity: the image id (it pins yosys, nextpnr and prjxray, and so the engine:
/// himbaechel or legacy) plus the part's chipdb package sha256 in that engine's family.
pub(crate) fn openxc7_identity(
    home: &ShortshiftHome,
    part: &str,
    family: crate::chipdb::Family,
) -> Result<ToolchainRuntimeConfig, String> {
    Ok(ToolchainRuntimeConfig::Openxc7 {
        version: crate::images::openxc7_image(home, family)?,
        chipdb_sha256: Some(crate::chipdb::require_in(home, part, family)?.1),
    })
}

/// The chipdb family an openxc7 vault flow name ([`crate::chipdb::openxc7_flow_name`]) ran.
pub(crate) fn openxc7_flow_family(flow: &str) -> crate::chipdb::Family {
    if flow == crate::chipdb::openxc7_flow_name(crate::chipdb::Family::Legacy) {
        crate::chipdb::Family::Legacy
    } else {
        crate::chipdb::Family::Himbaechel
    }
}

/// The build record's `toolchain_runtime_config` for an openxc7 identity.
pub(crate) fn openxc7_config_json(c: &ToolchainRuntimeConfig) -> Value {
    match c {
        ToolchainRuntimeConfig::Openxc7 { version, chipdb_sha256 } => {
            let mut v = json!({"image_id": version});
            if let Some(sha) = chipdb_sha256 {
                v["chipdb_sha256"] = json!(sha);
            }
            v
        }
        _ => unreachable!("openxc7 identities only"),
    }
}

/// The Vivado binary a build uses, found the way the build and `doctor` find it: the
/// `VIVADO_BIN` environment variable, else `VIVADO_BIN` in modules/vivado/config.mk, else
/// `vivado` on PATH (resolved through symlinks, so the install path names the version).
pub(crate) fn vivado_bin(env: Option<String>, config_mk: Option<&str>, on_path: Option<String>) -> Option<String> {
    let from_config = || {
        config_mk?.lines().find_map(|l| {
            let v = l.trim().strip_prefix("VIVADO_BIN")?.trim_start();
            let v = v.strip_prefix(":=").or_else(|| v.strip_prefix("?=")).or_else(|| v.strip_prefix('='))?;
            Some(v.trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    env.filter(|v| !v.is_empty()).or_else(from_config).or(on_path)
}

/// Vivado's identity under the constant-configuration assumption: the version Vivado
/// reports (`vivado -version`), else the one its install path names. Unparsable = error
/// (the run is then not recorded) — never a guessed identity.
fn vivado_identity(home: &ShortshiftHome) -> Result<ToolchainRuntimeConfig, String> {
    Ok(ToolchainRuntimeConfig::Vivado { version: vivado_version(home)? })
}

/// The version of the Vivado a build or the oracle runs: the binary found like the build
/// finds it ([`vivado_bin`]), asked with `-version` (~0.7 s; uniform for any install
/// layout), else the YYYY.N its install path names.
pub(crate) fn vivado_version(home: &ShortshiftHome) -> Result<String, String> {
    let cfg = std::fs::read_to_string(home.root.join("modules/vivado/config.mk")).ok();
    let on_path = std::process::Command::new("sh")
        .args(["-c", "command -v vivado"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|p| !p.is_empty())
        .map(|p| std::fs::canonicalize(&p).map(|c| c.display().to_string()).unwrap_or(p));
    let bin = vivado_bin(std::env::var("VIVADO_BIN").ok(), cfg.as_deref(), on_path)
        .ok_or("no Vivado found (set VIVADO_BIN, or put vivado on PATH)")?;
    // ask Vivado itself (~0.7 s; uniform for any install layout); the install path's
    // YYYY.N segment only when the binary cannot run
    let reported = std::process::Command::new(&bin)
        .arg("-version")
        .output()
        .ok()
        .and_then(|o| vivado_version_reported(&String::from_utf8_lossy(&o.stdout)));
    let version = reported.or_else(|| vivado_version_in_path(&bin)).ok_or_else(|| {
        format!("cannot tell the Vivado version: `{bin} -version` did not say and the path names none")
    })?;
    Ok(version)
}

/// The version `vivado -version` prints on its first line (`vivado v2025.2 (64-bit)`).
pub(crate) fn vivado_version_reported(out: &str) -> Option<String> {
    let v = out.lines().next()?.trim().strip_prefix("vivado v")?;
    let v: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    vivado_version_in_path(&v)
}

/// The Vivado version a binary's install path names (`.../2026.1/Vivado/bin/vivado` →
/// `2026.1`), if it names one.
pub(crate) fn vivado_version_in_path(bin: &str) -> Option<String> {
    bin.split('/')
        .find(|seg| {
            seg.len() == 6 && seg[..4].chars().all(|c| c.is_ascii_digit()) && seg[4..5] == *"."
        })
        .map(str::to_string)
}

/// Record one `ss build` attempt — succeeded OR failed. `decl` is the RESOLVED
/// declaration; `flow` the arbitrated flow ("bind"|"gens"|"mono"|"openxc7"|"vivado").
/// A failed attempt (engine failure — the build ran and the toolchain refused) lands on
/// the SAME build point a success would, with `outcome: "failed"` on its runtime record:
/// identities come from the environment prediction the collect probe already trusts
/// instead of the artifact the failure never produced.
pub fn record_ss_build(
    home: &ShortshiftHome,
    project: &Path,
    toolchain: Toolchains,
    flow: &str,
    floorplan: Option<&str>,
    fp_scope: Option<&str>,
    decl: &DesignDecl,
    resolved_params: &std::collections::BTreeMap<String, String>,
    wall_s: f64,
    outcome: RunOutcome,
    cache: CacheMode,
) -> Result<(), String> {
    use Toolchains::*;
    // The design fingerprint elaborates with slang, which only the opensstore image (or a
    // source checkout's image) carries. Without it there is nothing to key the record by:
    // say so and keep the build's own result.
    let elaborator = crate::images::svelab_image(home);
    if docker_image_id(&elaborator).is_err() {
        println!(
            "[vault] run not recorded: the design fingerprint needs the opensstore image \
             ({elaborator} is absent); `shortshift install opensstore` enables the vault"
        );
        return Ok(());
    }

    // the logical design: sv-elab over the resolved declaration (cost accepted).
    let mut leaves: Vec<(String, String)> = Vec::new();
    for f in &decl.data {
        leaves.push((f.clone(), data_leaf_sha256(&project.join(f))?));
    }
    if let Some(x) = &decl.xdc {
        leaves.push((x.clone(), data_leaf_sha256(&project.join(x))?));
    }
    let env = svelab::SvelabEnv {
        image: crate::images::svelab_image(home),
        repo_root: crate::arbitrate::mount_root(project, &decl.sources),
        with_xilinx_stubs: true,
        in_image: false,
    };
    let stubs_sha = svelab::sha256_bytes(svelab::XILINX_STUBS.as_bytes());
    let netlist = svelab::svelab_netlist_hash(&env, project, &decl.top, &decl.sources)?;
    let ldid = logical_design_id_from(&netlist, &leaves, &decl.top, &decl.part, Some(&stubs_sha))?;

    // identity + options per (toolchain, flow). opensstore answers through its adapter:
    // attested from the build's own outputs on success, predicted from the same inputs
    // and environment on failure (the failed attempt lands on the point a success would).
    let mut point: Option<PointRecord> = None;
    let (config, options, extra): (ToolchainRuntimeConfig, Value, Value) = match (toolchain, flow) {
        (Opensstore, _) => {
            let attest = outcome.is_ok();
            // the floorplan the engine keys: the CLI's, else the plan default. An attested
            // gens run reads its own record and takes only a CLI floorplan (to refuse a
            // record that predates floorplan keys); an attested bind reads bind_stats.
            let fp_path = match (flow, attest) {
                ("mono", _) | ("bind", true) => None,
                ("gens", true) => floorplan.map(std::path::PathBuf::from),
                _ => Some(match floorplan {
                    Some(f) => std::path::PathBuf::from(f),
                    None => plan_default_floorplan(project, decl.plan.as_deref())?,
                }),
            };
            let no_knobs = BTreeMap::new();
            let r = super::adapter::point(
                home,
                &super::adapter::PointQuery {
                    flow,
                    part: &decl.part,
                    project,
                    top: &decl.top,
                    floorplan: fp_path.as_deref(),
                    fp_scope,
                    point: None,
                    knobs: &no_knobs,
                    attest,
                },
            )?;
            let out = (
                super::adapter::runtime_config(&r),
                r.options.clone(),
                Value::Object(r.extra.clone()),
            );
            point = Some(r);
            out
        }
        (Openxc7, f) => {
            let config = openxc7_identity(home, &decl.part, openxc7_flow_family(f))?;
            let extra = if outcome.is_ok() {
                let fasm = project.join(format!("build/openxc7/{}.fasm", decl.top));
                json!({"fasm_sha256": data_leaf_sha256(&fasm)?})
            } else {
                json!({})
            };
            (config, json!({}), extra)
        }
        (Vivado, _) => {
            let extra = if outcome.is_ok() {
                let bit = project.join(format!("build/vivado/{}.bit", decl.top));
                // usage is build-time knowledge — record it (the stats pages' usage
                // column compares area across flows; viewers must never re-derive it
                // from the wipeable build dir)
                let util_path = project.join("build/vivado/util.rpt");
                let util_rpt = std::fs::read_to_string(&util_path)
                    .map_err(|e| format!("cannot read {}: {e}", util_path.display()))?;
                json!({
                    "bit_sha256": data_leaf_sha256(&bit)?,
                    "utilization": parse_vivado_utilization(&util_rpt)?,
                    "util_rpt_sha256": svelab::sha256_bytes(util_rpt.as_bytes()),
                })
            } else {
                json!({})
            };
            (vivado_identity(home)?, json!({}), extra)
        }
    };

    let tcid = toolchain_runtime_config_id(&config);
    let options = option_point(options, toolchain, decl.yosys_flags.as_deref());
    let bid = build_id(&ldid, &tcid, &options);
    let vault = Vault::of(project);
    vault.record_design(
        &ldid,
        &json!({
            "schema": 1,
            "hasher": svelab::HASHER,
            "netlist_sha256": netlist,
            "xilinx_stubs_sha256": stubs_sha,
            "sources": decl.sources,
            "data_leaves": leaves.iter().cloned().collect::<BTreeMap<_, _>>(),
            "top": decl.top,
            "part": decl.part,
        }),
    )?;
    // config-label ANNOTATION beside the identity (viewer disambiguation: configs like
    // cpu_farm n=2 vs n=4 share top/sources — the N lives inside generated RTL).
    if !resolved_params.is_empty() {
        vault.record_design_params(&ldid, resolved_params)?;
    }
    let config_json = match &config {
        ToolchainRuntimeConfig::Adapter { fields, .. } => Value::Object(fields.clone()),
        ToolchainRuntimeConfig::Openxc7 { .. } => openxc7_config_json(&config),
        ToolchainRuntimeConfig::Vivado { version } => json!({"version": version}),
    };
    vault.record_build(
        &ldid,
        &bid,
        &json!({
            "schema": 1,
            "logical_design_id": ldid,
            "toolchain_runtime_config_id": tcid,
            "toolchain": toolchain.to_string(),
            "toolchain_runtime_config": config_json,
            "options": options,
        }),
    )?;
    let now = epoch_ms();
    let mut record = json!({
        "schema": 1,
        "machine": super::machine::machine_profile(),
        "recorded_at_epoch_ms": now,
        "recorded_by": "ss-build",
        "flow": flow,
        // on a failed attempt this is time-to-fail — consumers of runtime numbers must
        // filter on `outcome` (absent = ok on pre-outcome records).
        "wall_s": wall_s,
        "outcome": outcome.as_str(),
        // What the store was ALLOWED to serve. Provenance, not key material —
        // absent on pre-field rows, which are therefore unknown, never assumed warm.
        "cache_mode": cache.as_str(),
    });
    // Co-load honesty: when the driver declares concurrent build slots, stamp the row — a
    // runtime measured under contention stays distinguishable from an exclusive one.
    if let Some(slots) = declared_build_slots() {
        record["build_slots"] = json!(slots);
    }
    // Comparison provenance: what each flow actually ran with, so a row can
    // be judged apples-to-apples later without re-deriving it from make files.
    record["provenance"] = flow_provenance(project, toolchain, flow, decl, wall_s);
    if let RunOutcome::Failed { rc } = outcome {
        record["rc"] = json!(rc);
    }
    // The trace-hit vector (which stores served a bind) rides the adapter's extra.
    // ARTIFACT PINNING: hardlink the bind's store packages (success package, failure
    // records, the gen obits the pinned bind_stats names) into .vault/<ldid>/artifacts/ so
    // this row's evidence survives .sstore/build wipes; the row carries artifact_package /
    // artifact_failures. Freshness gate: only trust a bind_stats written by THIS run — a
    // run that died before bind-key computation must not inherit a stale key (never
    // inherit provenance).
    if let Some(r) = point.as_ref().filter(|_| flow == "bind") {
        let run_start_ms = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64)
            .saturating_sub((wall_s * 1000.0) as u64 + 5_000);
        let key = r
            .artifact_key
            .clone()
            .filter(|_| r.artifact_mtime_ms.is_some_and(|t| t >= run_start_ms));
        match key {
            Some(k) => {
                match super::pin::pin_bind_artifacts(project, &vault.artifacts_dir(&ldid), &k) {
                    Ok(p) => {
                        if let Some(rel) = &p.package {
                            record["artifact_package"] = json!(rel);
                        }
                        if !p.failures.is_empty() {
                            record["artifact_failures"] = json!(p.failures);
                        }
                        println!(
                            "[vault] pinned bind {}… artifacts: package={} failure records={} \
                         gen obits={}",
                            &k[..16],
                            p.package.is_some(),
                            p.failures.len(),
                            p.gens_pinned
                        );
                    }
                    Err(e) => println!("[vault] WARNING: artifact pin failed: {e}"),
                }
            }
            None => println!(
                "[vault] artifacts not pinned: no bind_stats from THIS run (died before the \
                 bind key, or pre-amendment engine)"
            ),
        }
    }
    // Usage evidence: the file the row's area numbers come from, kept beside the
    // row so LUT cells/halves/sites can be recounted after `build/` is wiped. The bind
    // already pins its package.
    if outcome.is_ok() {
        let evidence: Vec<String> = match toolchain {
            Vivado => vec!["build/vivado/util.rpt".into()],
            Openxc7 => vec![format!("build/openxc7/{}_routed.json", decl.top)],
            Opensstore => point.as_ref().map(|r| r.evidence.clone()).unwrap_or_default(),
        };
        if !evidence.is_empty() {
            match super::pin::pin_build_evidence(
                project,
                &vault.artifacts_dir(&ldid),
                &format!("{bid}/{now}"),
                &evidence,
            ) {
                Ok(p) if !p.is_empty() => record["artifact_evidence"] = json!(p),
                Ok(_) => println!("[vault] usage evidence not pinned: {evidence:?} absent"),
                Err(e) => println!("[vault] WARNING: evidence pin failed: {e}"),
            }
        }
    }
    if let (Value::Object(m), Value::Object(e)) = (&mut record, extra) {
        m.extend(e);
    }
    vault.append_runtime(&ldid, &bid, now, &record)?;
    println!(
        "[vault] {} run recorded: design {}… build {}… wall {wall_s:.3}s",
        outcome.as_str(),
        &ldid[..16],
        &bid[..16]
    );
    // vivado's fmax is its own timing report — record it as this build's oracle reading
    // (the fasm2bels oracle is for nextpnr artifacts and never runs here).
    if outcome.is_ok() && toolchain == Vivado {
        record_vivado_native_timing(&vault, &ldid, &bid, project, &config)?;
    }
    Ok(())
}

/// Used/available counts from a Vivado `report_utilization` table (`util.rpt`) — the
/// four resources the stats pages compare across flows. Row shape:
/// `| Slice LUTs | 5942 | 0 | 0 | 65200 | 9.11 |` — integer columns are
/// Used/Fixed[/Prohibited]/Available (the trailing Util% is not an integer and drops
/// out), so used = first, available = last. A missing resource row is a hard error
/// (never record a reading that silently says nothing).
pub fn parse_vivado_utilization(rpt: &str) -> Result<Value, String> {
    let wanted: [(&[&str], &str); 4] = [
        (&["Slice LUTs"], "luts"),
        (&["Slice Registers"], "ffs"),
        (&["Block RAM Tile"], "bram_tiles"),
        (&["DSPs", "DSP48E1 only"], "dsps"),
    ];
    let mut out = serde_json::Map::new();
    for line in rpt.lines() {
        let cols: Vec<&str> = line.split('|').map(str::trim).collect();
        if cols.len() < 4 {
            continue;
        }
        for (labels, key) in &wanted {
            if labels.contains(&cols[1]) && !out.contains_key(*key) {
                let nums: Vec<u64> = cols[2..]
                    .iter()
                    .filter_map(|c| c.replace(',', "").parse::<u64>().ok())
                    .collect();
                if nums.len() >= 2 {
                    out.insert(
                        (*key).into(),
                        json!({"used": nums[0], "available": nums[nums.len() - 1]}),
                    );
                }
            }
        }
    }
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|(_, k)| !out.contains_key(*k))
        .map(|(l, _)| l[0])
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "util.rpt is missing resource row(s) {missing:?} — report_utilization \
             shape drifted?"
        ));
    }
    Ok(Value::Object(out))
}

/// Per-flow facts a cross-flow comparison depends on. Static facts come
/// from the flow definition (the make files are the authority; this restates them so
/// the row is self-describing), measured ones from the build's own outputs.
pub fn flow_provenance(
    project: &Path,
    toolchain: Toolchains,
    flow: &str,
    decl: &DesignDecl,
    wall_s: f64,
) -> Value {
    use Toolchains::*;
    let mut p = serde_json::Map::new();
    let xdc = decl
        .xdc
        .as_ref()
        .and_then(|x| std::fs::read_to_string(project.join(x)).ok())
        .map(|t| parse_xdc_clocks(&t))
        .unwrap_or(Value::Null);
    p.insert("xdc_clocks".into(), xdc);
    match (toolchain, flow) {
        (Vivado, _) => {
            p.insert(
                "synthesis".into(),
                json!("vivado synth_design -directive RuntimeOptimized"),
            );
            p.insert(
                "threads".into(),
                json!("vivado default (general.maxThreads, up to 8)"),
            );
            if let Ok(log) = std::fs::read_to_string(project.join("build/vivado/vivado.log")) {
                let stages = parse_vivado_stages(&log);
                let sum: f64 = stages.values().sum();
                p.insert("vivado_stage_s".into(), json!(stages));
                // wall − timed stages = Vivado startup (license, IP repo load, exit)
                p.insert("vivado_startup_s".into(), json!((wall_s - sum).max(0.0)));
            }
        }
        (Openxc7, f) => {
            p.insert(
                "synthesis".into(),
                json!("yosys read_verilog + synth_xilinx -flatten"),
            );
            p.insert(
                "nextpnr".into(),
                json!(match openxc7_flow_family(f) {
                    crate::chipdb::Family::Legacy =>
                        "nextpnr-xilinx stock openxc7 (pinned by the image id)",
                    crate::chipdb::Family::Himbaechel =>
                        "nextpnr-himbaechel xilinx, openXC7/nextpnr integration (pinned by the image id)",
                }),
            );
            p.insert("router".into(), json!("router2"));
            p.insert(
                "threads".into(),
                json!("router2 quadrant threads (4) + serial pass"),
            );
        }
        (Opensstore, f) => {
            p.insert(
                "synthesis".into(),
                json!("yosys read_slang + synth_xilinx -flatten"),
            );
            p.insert(
                "nextpnr".into(),
                json!(if f == "mono" || f == "mono-fp" {
                    "nextpnr-xilinx opensstore fork (pinned by the image id)"
                } else {
                    "nextpnr-xilinx opensstore fork (pinned by nextpnr_sha256)"
                }),
            );
            p.insert("router".into(), json!("router2 (+ --timing-allow-fail)"));
            p.insert(
                "threads".into(),
                json!("router2 quadrant threads (4) + serial pass"),
            );
        }
    }
    Value::Object(p)
}

/// `create_clock -period 10.000 -name clk [get_ports clk]` lines of an XDC, in file
/// order: `[{name, period_ns, target}]`. Unnamed clocks take their target as name.
pub fn parse_xdc_clocks(xdc: &str) -> Value {
    let mut out = Vec::new();
    for line in xdc.lines() {
        let l = line.trim();
        if l.starts_with('#') || !l.contains("create_clock") {
            continue;
        }
        let toks: Vec<&str> = l.split_whitespace().collect();
        let after = |flag: &str| {
            toks.iter()
                .position(|t| *t == flag)
                .and_then(|i| toks.get(i + 1))
                .map(|s| s.trim_matches(|c| c == '[' || c == ']' || c == '{' || c == '}'))
        };
        let period = after("-period").and_then(|s| s.parse::<f64>().ok());
        let target = l.rsplit_once("get_ports").map(|(_, t)| {
            t.trim()
                .trim_matches(|c| c == '[' || c == ']' || c == '{' || c == '}')
                .to_string()
        });
        let name = after("-name").map(String::from).or_else(|| target.clone());
        if let Some(period) = period {
            out.push(json!({"name": name, "period_ns": period, "target": target}));
        }
    }
    Value::Array(out)
}

/// The `==> <stage>: <secs>s` lines modules/vivado/vivado.tcl prints around every
/// stage → {stage: seconds}.
pub fn parse_vivado_stages(log: &str) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for line in log.lines() {
        let Some(rest) = line.strip_prefix("==> ") else {
            continue;
        };
        let Some((stage, secs)) = rest.split_once(": ") else {
            continue;
        };
        if let Ok(v) = secs.trim().trim_end_matches('s').parse::<f64>() {
            out.insert(stage.trim().to_string(), v);
        }
    }
    out
}

/// One clock of a parsed Vivado native timing report (report_timing_summary shape).
#[derive(Clone, Debug, PartialEq)]
pub struct VivadoClock {
    pub name: String,
    pub period_ns: String, // the report's own token — provenance, not arithmetic input
    pub fmax_mhz: f64,     // 1000 / (period - WNS)
    pub wns_ns: f64,
    pub whs_ns: Option<f64>,
}

/// Parse a Vivado `timing.rpt` (report_timing_summary): the Clock Summary table gives
/// name + period, the Intra Clock Table gives per-clock WNS/WHS; fmax = 1000/(period −
/// WNS). Returns clocks sorted CRITICAL-FIRST (ascending fmax) — readers that take the
/// first clock and readers that take the min agree. Zero parsable clocks = hard error
/// (never record a reading that silently says nothing).
pub fn parse_vivado_timing(rpt: &str) -> Result<Vec<VivadoClock>, String> {
    // section rows: "<name> {a b} <period> <freq>" / "<name> <wns> <tns> ... <whs> ...".
    let rows = |section: &str, skip_to_dashes: bool| -> Vec<Vec<String>> {
        let mut out = Vec::new();
        let Some(at) = rpt.find(section) else {
            return out;
        };
        let mut in_rows = !skip_to_dashes;
        for line in rpt[at..].lines().skip(1) {
            let t: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            if !in_rows {
                // the COLUMN ruler ("-----   -------  …") has multiple dash tokens;
                // the section's own full-width separator line is a single one.
                in_rows = t.len() >= 2 && t.iter().all(|w| w.starts_with('-'));
                continue;
            }
            if t.is_empty() {
                break; // blank line ends the table
            }
            out.push(t);
        }
        out
    };
    let mut slacks = std::collections::BTreeMap::new();
    for t in rows("| Intra Clock Table", true) {
        if t.len() >= 6
            && let (Ok(wns), whs) = (t[1].parse::<f64>(), t[5].parse::<f64>().ok())
        {
            slacks.insert(t[0].clone(), (wns, whs));
        }
    }
    let mut clocks = Vec::new();
    for t in rows("| Clock Summary", true) {
        // name {rise fall} period freq → waveform is two tokens; period is len-2
        if t.len() < 5 {
            continue;
        }
        let (name, period_tok) = (t[0].clone(), t[t.len() - 2].clone());
        let Ok(period) = period_tok.parse::<f64>() else {
            continue;
        };
        let Some((wns, whs)) = slacks.get(&name).copied() else {
            continue; // unconstrained-path clocks carry no WNS — no fmax claim to make
        };
        let denom = period - wns;
        if denom <= 0.0 {
            return Err(format!(
                "vivado timing: clock {name} period {period} − WNS {wns} is non-positive"
            ));
        }
        clocks.push(VivadoClock {
            name,
            period_ns: period_tok,
            fmax_mhz: (100000.0 / denom).round() / 100.0,
            wns_ns: wns,
            whs_ns: whs,
        });
    }
    if clocks.is_empty() {
        return Err(
            "vivado timing.rpt: no clock with both a period and a WNS — refusing \
                    to record an empty reading"
                .into(),
        );
    }
    clocks.sort_by(|a, b| a.fmax_mhz.total_cmp(&b.fmax_mhz));
    Ok(clocks)
}

/// Whether a Vivado timing report says the design has no clocks: Vivado's own sentence,
/// written when no clock is constrained (a combinational design has none to constrain).
pub(crate) fn has_no_clocks(rpt: &str) -> bool {
    rpt.contains("There are no user specified timing constraints.")
}

/// Record a successful vivado build's NATIVE timing as its oracle reading — the vivado
/// row's fmax is Vivado's own report, not the fasm2bels oracle (which exists to
/// give NEXTPNR artifacts a real STA; vivado already has one). The reading is fully
/// deterministic (no date/host), so its content-addressed key makes re-records
/// byte-identical — record_oracle's append-only rewrite rule holds for free.
fn record_vivado_native_timing(
    vault: &Vault,
    ldid: &str,
    bid: &str,
    project: &Path,
    config: &ToolchainRuntimeConfig,
) -> Result<(), String> {
    let rpt_path = project.join("build/vivado/timing.rpt");
    let rpt = std::fs::read_to_string(&rpt_path)
        .map_err(|e| format!("cannot read {}: {e}", rpt_path.display()))?;
    if has_no_clocks(&rpt) {
        // a purely combinational design (or one with no clock constraint): nothing to
        // read an fmax from, which is not an error
        println!("[vault] no timing reading: the design has no clock (no fmax to report)");
        return Ok(());
    }
    let clocks = parse_vivado_timing(&rpt)?;
    let version = match config {
        ToolchainRuntimeConfig::Vivado { version } => version.clone(),
        _ => unreachable!("vivado-native timing on a non-vivado build"),
    };
    let reading = json!({
        "source": "vivado-native-timing",
        "fidelity_class": "vivado-native",
        "vivado_version": version,
        "timing_rpt_sha256": svelab::sha256_bytes(rpt.as_bytes()),
        "clocks": clocks.iter().map(|c| json!({
            "name": c.name,
            "period_ns": c.period_ns,
            "fmax_mhz": c.fmax_mhz,
            "wns_ns": c.wns_ns,
            "whs_ns": c.whs_ns,
        })).collect::<Vec<_>>(),
    });
    let key = svelab::sha256_bytes(reading.to_string().as_bytes());
    vault.record_oracle(ldid, bid, &key, std::slice::from_ref(&reading))?;
    let crit = &clocks[0];
    println!(
        "[vault] vivado native timing recorded: fmax={} MHz (clock {}, WNS {} ns)",
        crit.fmax_mhz, crit.name, crit.wns_ns
    );
    Ok(())
}

#[cfg(test)]
#[path = "../tests/vault_auto_tests.rs"]
mod tests;
