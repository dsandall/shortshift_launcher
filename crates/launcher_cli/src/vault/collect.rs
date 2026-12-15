//! collect — build vault data across the range a toolchain exposes, by driving
//! `shortshift build` itself.
//!
//! opensstore names its points and answers for each one through the adapter protocol
//! (`sstore vault describe|point`, vault/adapter.rs); openxc7 collects its one default
//! monolithic point here. Asking for an unsupported point is a hard error naming the
//! valid set, never a silent skip.
//!
//! Every runtime record carries the machine's hardware/software listing
//! (`machine::machine_profile`); the nextpnr fmax is recorded as provenance but NEVER
//! citable (the Vivado oracle is the only citable fmax) — hence the oracle step after
//! every build.

use super::machine::machine_profile;
use super::auto::{plan_default_floorplan, sstore_bin};
use crate::ShortshiftHome;
use crate::toolchain_stubs::Toolchains;
use crate::vault::model::*;
use crate::vault::store::Vault;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The design manifest from the project's shortshift.toml [design] declaration — the
/// ONE source (the former Makefile-scraping fallback is deliberately gone).
pub fn design_manifest(
    project: &Path,
    params: &BTreeMap<String, String>,
) -> Result<DesignManifest, String> {
    let d = crate::design_decl::DesignDecl::load(project)?;
    // Parameterized designs: run the declared prepare hook at the REQUESTED params
    // (--param, defaulted) so sources/plan/data reflect the generated design — each
    // param variant lands under its own logical design id.
    let d = if d.prepare.is_some() || !params.is_empty() {
        let resolved = d.resolve_params(params)?;
        {
            let image = crate::ShortshiftHome::from_env().ok().and_then(|h| crate::run::image(&h).ok());
            crate::arbitrate::run_prepare(project, &d, &resolved, image.as_deref())?
        }
    } else {
        d
    };
    // Data leaves: declared non-HDL inputs (firmware images) + the XDC (pin mapping) —
    // design configuration shared by every flow. Shas filled by the caller.
    let mut data_leaves: Vec<(String, String)> =
        d.data.iter().map(|f| (f.clone(), String::new())).collect();
    if let Some(x) = &d.xdc {
        data_leaves.push((x.clone(), String::new()));
    }
    Ok(DesignManifest {
        sources: d.sources,
        data_leaves,
        top: d.top,
        part: d.part,
        plan: d.plan,
    })
}

/// Docker image id — identity carrier for container-run flows (the image pins every
/// in-image tool version). Hard error when the image is absent.
pub(crate) fn docker_image_id(tag: &str) -> Result<String, String> {
    let out = Command::new("docker")
        .args(["image", "inspect", "-f", "{{.Id}}", tag])
        .output()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "docker image {tag} not present — build it first (its id is identity material)"
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// How host-side `sstore oracle` reaches its container half. With the `sta` add-on, the
/// runner uses that one image (STA_IMAGE) and the jar unpacked from it, so the oracle
/// needs nothing beyond Docker and host Vivado. Without it, the runner's legacy
/// two-image layout under a source checkout applies (no extra arguments; xc7a50t only).
/// A part outside the image's xc7a50t also gets its oracle-data package (built on demand):
/// `--oracle-data` puts its files' shas into the reading's key, and `STA_ORACLE_DATA`
/// hands it to run_sta.sh and sta_fidelity.sh.
pub struct OracleSetup {
    pub args: Vec<String>,
    pub envs: Vec<(String, String)>,
}

pub fn oracle_setup(home: &ShortshiftHome, part: &str) -> Result<OracleSetup, String> {
    let Some(img) = crate::images::addon_installed(home, "sta")? else {
        if !crate::oracle_data::in_image(part) {
            return Err(format!(
                "the Vivado STA oracle for {part} needs its containers: \
                 `shortshift addon install sta`"
            ));
        }
        if crate::images::installed(home, crate::toolchain_stubs::Toolchains::Opensstore)?
            .is_some()
        {
            return Err(
                "the Vivado STA oracle needs its containers: `shortshift addon install sta`"
                    .into(),
            );
        }
        return Ok(OracleSetup { args: vec![], envs: vec![] });
    };
    let jar = crate::images::addon_dir(home, "sta").join("rapidwright.jar");
    let runner = home.root.join("modules/sta/run_sta.sh");
    let mut setup = OracleSetup {
        args: vec![
            "--runner".into(),
            runner.display().to_string(),
            "--rapidwright-jar".into(),
            jar.display().to_string(),
        ],
        envs: vec![("STA_IMAGE".into(), img.image_id.clone())],
    };
    // the Vivado version is key material: declare the one this machine's Vivado reports
    // (found like a vivado build finds it); without a Vivado the oracle cannot run anyway
    let v = super::auto::vivado_version(home)?;
    setup.args.extend(["--vivado-version".into(), v]);
    if !crate::oracle_data::in_image(part) {
        let (dir, _) = crate::oracle_data::ensure(home, part, &img)?;
        let dir = dir.display().to_string();
        setup.args.extend(["--oracle-data".into(), dir.clone()]);
        setup.envs.push(("STA_ORACLE_DATA".into(), dir));
    }
    Ok(setup)
}

/// PHASE 2 runner: fan the deferred oracle jobs out over a bounded worker pool; results
/// return over a channel and the vault records them serially on this thread. Per-job
/// failures are named and counted, never abort the batch; a nonzero count fails the
/// collect at the END (a missing reading must be loud, but one broken point
/// must not orphan the others' readings).
#[allow(clippy::too_many_arguments)]
fn run_oracle_jobs(
    home: &ShortshiftHome,
    sstore: &Path,
    project: &Path,
    vault: &Vault,
    ldid: &str,
    part: &str,
    jobs: Vec<OracleJob>,
    period: &str,
    force: bool,
    workers: usize,
    fidelity: bool,
) -> Result<(), String> {
    if jobs.is_empty() {
        return Ok(());
    }
    // one config write BEFORE the pool: concurrent identical writes could tear a read
    crate::opensstore_driver::write_config(home, project)?;
    let sta = oracle_setup(home, part)?;
    let sta = &sta;
    let n = jobs.len();
    let workers = workers.clamp(1, n);
    println!("[vault] oracle phase: {n} reading(s) across {workers} worker(s)");
    let queue = std::sync::Mutex::new(jobs);
    let (tx, rx) = std::sync::mpsc::channel::<(OracleJob, Result<(String, Value), String>)>();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let (tx, queue) = (tx.clone(), &queue);
            scope.spawn(move || {
                loop {
                    let Some(job) = queue.lock().expect("queue lock").pop() else {
                        return;
                    };
                    // Package-dir jobs stage into build/ first: the STA runner writes
                    // reconstruction scratch into its dir (run_sta.sh contract — the
                    // engine's compiler-zone guard is load-bearing), and a published
                    // package is immutable. Per-job dirs keep the pool collision-free;
                    // the oracle memo keys on fasm CONTENT, so staging changes nothing.
                    let r = if job.dir.starts_with(".sstore/") {
                        let stage_rel = format!("build/oracle-stage/{}", &job.bid[..12]);
                        let stage = project.join(&stage_rel);
                        std::fs::create_dir_all(&stage)
                            .map_err(|e| format!("cannot create {}: {e}", stage.display()))
                            .and_then(|()| {
                                std::fs::copy(
                                    project.join(&job.dir).join(&job.fasm),
                                    stage.join(&job.fasm),
                                )
                                .map_err(|e| format!("cannot stage {}: {e}", job.fasm))
                            })
                            .and_then(|_| {
                                artifact_oracle(
                                    sstore, project, &stage_rel, &job.fasm, &job.top, &job.prefix,
                                    period, force, sta,
                                )
                            })
                    } else {
                        artifact_oracle(
                            sstore, project, &job.dir, &job.fasm, &job.top, &job.prefix, period,
                            force, sta,
                        )
                    };
                    if tx.send((job, r)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        let mut failed = 0usize;
        let mut fidelity_failed = 0usize;
        for (job, r) in rx {
            match r {
                Ok((okey, reading)) => {
                    if let Err(e) =
                        vault.record_oracle(ldid, &job.bid, &okey, std::slice::from_ref(&reading))
                    {
                        println!("[vault] {}: oracle record FAILED: {e}", job.label);
                        failed += 1;
                        continue;
                    }
                    println!(
                        "[vault] {}: oracle class={} fmax={}",
                        job.label,
                        reading
                            .get("fidelity_class")
                            .and_then(Value::as_str)
                            .unwrap_or("?"),
                        match reading_fmax(&reading) {
                            Some((f, clk)) => format!("{f:.2} MHz (clock {clk})"),
                            None => "none (no trustworthy number for this class)".to_string(),
                        }
                    );
                    // the gate runs here, one at a time (Vivado), while workers go on
                    if fidelity {
                        match sta_fidelity(home, project, &job, &okey, sta).and_then(|v| {
                            vault.record_sta_fidelity(ldid, &job.bid, &okey, &v)?;
                            Ok(v)
                        }) {
                            Ok(v) => {
                                let verdict = v["verdict"].as_str().unwrap_or("?");
                                println!(
                                    "[vault] {}: sta-fidelity {verdict} (logic diffs \
                                     remaining {}, excluded {})",
                                    job.label,
                                    v["logic_or_signal_routing_diffs"]["remaining"],
                                    v["logic_or_signal_routing_diffs"]["excluded"],
                                );
                                if verdict != "PASS" {
                                    fidelity_failed += 1;
                                }
                            }
                            Err(e) => {
                                println!("[vault] {}: sta-fidelity FAILED to run: {e}", job.label);
                                fidelity_failed += 1;
                            }
                        }
                    }
                }
                Err(e) => {
                    println!("[vault] {}: oracle FAILED: {e}", job.label);
                    failed += 1;
                }
            }
        }
        if failed > 0 {
            return Err(format!(
                "{failed} of {n} oracle reading(s) failed — see above"
            ));
        }
        if fidelity_failed > 0 {
            return Err(format!(
                "{fidelity_failed} of {n} sta-fidelity check(s) did not PASS — see above"
            ));
        }
        Ok(())
    })
}

/// sta-fidelity on one oracle reading (`vault collect --fidelity`): modules/sta/
/// sta_fidelity.sh rebuilds a bitstream from the checkpoint the oracle timed (kept in its
/// action package, so a memoized reading is checkable too) and diffs it against
/// nextpnr's own bitstream beside the FASM. A FAIL is a verdict, returned like a PASS;
/// Err means the gate could not run.
fn sta_fidelity(
    home: &ShortshiftHome,
    project: &Path,
    job: &OracleJob,
    okey: &str,
    sta: &OracleSetup,
) -> Result<Value, String> {
    let fasm = project.join(&job.dir).join(&job.fasm);
    let out = project.join("build/sta-fidelity").join(&okey[..16]);
    let rc = Command::new("bash")
        .arg(home.root.join("modules/sta/sta_fidelity.sh"))
        .arg("--fasm")
        .arg(&fasm)
        .arg("--bit")
        .arg(fasm.with_extension("bit"))
        .arg("--dcp")
        .arg(project.join(format!(".sstore/actions/oracle/{okey}/bind_inter.dcp")))
        .arg("--out")
        .arg(&out)
        .args(["--label", &job.label])
        .envs(sta.envs.iter().map(|(k, v)| (k, v)))
        .status()
        .map_err(|e| format!("cannot spawn sta_fidelity.sh: {e}"))?;
    match rc.code() {
        Some(0 | 10) => Vault::read_json(&out.join("sta_fidelity.json")),
        c => Err(format!("sta_fidelity.sh failed (rc={c:?}) — no verdict")),
    }
}

/// --print-key first (deterministic key, no run), then the measurement, then the
/// reading from the oracle action package. The oracle contract is `--runtime-config
/// build/runtime.toml`; a mono-only collect never wrote one (the mono flow is pure
/// docker-make), so ensure it exists — same writer as every arbitrated build.
#[allow(clippy::too_many_arguments)]
fn artifact_oracle(
    sstore: &Path,
    project: &Path,
    dir: &str,
    fasm: &str,
    top: &str,
    prefix: &str,
    period: &str,
    force: bool,
    sta: &OracleSetup,
) -> Result<(String, Value), String> {
    let base = |cmd: &mut Command| {
        cmd.args([
            "oracle",
            "--runtime-config",
            "build/runtime.toml",
            "--period",
            period,
            "--artifact-dir",
            dir,
            "--artifact-fasm",
            fasm,
            "--artifact-top",
            top,
            "--artifact-prefix",
            prefix,
        ])
        .args(&sta.args)
        .envs(sta.envs.iter().map(|(k, v)| (k, v)))
        .current_dir(project);
    };
    let mut kc = Command::new(sstore);
    base(&mut kc);
    kc.arg("--print-key");
    let out = kc
        .output()
        .map_err(|e| format!("cannot spawn sstore oracle --print-key: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "oracle --print-key failed (rc={:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let key_info: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("oracle --print-key emitted non-json: {e}"))?;
    let okey = key_info
        .get("oracle_action_key")
        .and_then(Value::as_str)
        .ok_or("print-key output missing oracle_action_key")?
        .to_string();

    let mut rc_cmd = Command::new(sstore);
    base(&mut rc_cmd);
    if force {
        rc_cmd.arg("--force");
    }
    let rc = rc_cmd
        .status()
        .map_err(|e| format!("cannot spawn sstore oracle: {e}"))?;
    if !rc.success() {
        return Err(format!(
            "sstore oracle (artifact {dir}/{fasm}) failed (rc={:?}) — no reading recorded",
            rc.code()
        ));
    }
    let reading =
        Vault::read_json(&project.join(format!(".sstore/actions/oracle/{okey}/oracle.json")))?;
    Ok((okey, reading))
}

pub(crate) fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis()
}

/// One deferred oracle measurement: every input is CONTENT-ADDRESSED or immutable by
/// the time phase 2 runs (the bind package dir; mono's build/opensstore, which no bind
/// point touches), so jobs parallelize safely after the serial build phase — builds
/// keep exclusive use of the machine (runtime rows are measured data), oracles don't
/// need it (fmax is analysis, not wall-clock).
struct OracleJob {
    bid: String,
    label: String,
    dir: String,
    fasm: String,
    top: String,
    prefix: String,
}

/// Collect an adapter toolchain's points for one example (opensstore today). The
/// toolchain names its points (`vault describe`) and answers each one (`vault point`):
/// predict the build id, skip what the vault already holds, run `shortshift build` with
/// the point's environment, attest the result, record the build and a runtime row, then
/// queue the oracle. Builds run strictly serially (runtime rows are measured data);
/// oracle readings run in parallel afterwards.
#[allow(clippy::too_many_arguments)]
pub fn collect_opensstore(
    home: &ShortshiftHome,
    project: &Path,
    period: &str,
    force_oracle: bool,
    remeasure: bool,
    only: Option<&str>,
    params: &BTreeMap<String, String>,
    floorplan: Option<&str>,
    oracle_jobs: usize,
    knobs: &BTreeMap<String, String>,
    fp_scope: Option<&str>,
    fidelity: bool,
) -> Result<(), String> {
    let decl = crate::design_decl::DesignDecl::load(project)?;
    // the STA oracle times every collected point: resolve it (and build the part's
    // oracle data outside the xc7a50t) before any build, so a part it cannot time fails
    // up front; the oracle phase resolves the same, now installed, data again
    oracle_setup(home, &decl.part)?;
    let yflags = decl.yosys_flags;
    let desc = super::adapter::describe(home)?;
    // --only names one point by label; anything else is a hard error naming the valid set
    // (never a silent no-op filter). Without it, the stock points run; the rest are
    // collected only when named.
    let labels: Vec<&str> = desc.points.iter().map(|p| p.label.as_str()).collect();
    if let Some(o) = only
        && desc.point(o).is_none()
    {
        return Err(format!("--only {o:?}: not a collect point; valid: {labels:?}"));
    }
    let selected: Vec<_> = desc
        .points
        .iter()
        .filter(|p| only.map_or(p.stock, |o| p.label == o))
        .collect();
    let needs = |p: &&shortshift_contract::adapter::PointDef, what: &str| {
        p.requires.iter().any(|r| r == what)
    };
    if fp_scope.is_some() && !selected.iter().any(|p| needs(p, "fp_scope")) {
        return Err("--fp-scope names one point's scope: name that point with --only".into());
    }
    if let Some(p) = selected.iter().find(|p| needs(p, "fp_scope"))
        && fp_scope.is_none()
    {
        return Err(format!("--only {} requires --fp-scope", p.label));
    }
    // custom knobs deviate ONE named point that takes them, never the whole sweep (a
    // sweep is the stock dataset)
    if !knobs.is_empty() && !(only.is_some() && selected.iter().all(|p| p.takes_knobs)) {
        let takers: Vec<&str> =
            desc.points.iter().filter(|p| p.takes_knobs).map(|p| p.label.as_str()).collect();
        return Err(format!("--knob deviates one point: name it with --only {}", takers.join(" | ")));
    }
    let project = project
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;

    // ── the logical design, fingerprinted once ──────────────────────────────────────────
    let mut manifest = design_manifest(&project, params)?;
    crate::chipdb::ensure_in(
        home,
        &manifest.part,
        crate::opensstore_driver::Engine::installed(home)?.family(),
        false,
    )?;
    for (path, sha) in &mut manifest.data_leaves {
        *sha = data_leaf_sha256(&project.join(path.as_str()))?;
    }
    let env = svelab::SvelabEnv {
        image: crate::images::svelab_image(home),
        repo_root: crate::arbitrate::mount_root(&project, &manifest.sources),
        in_image: false,
        // whole-design tops instantiate primitives (BUFG…) — stubs required, and their
        // sha is key material below (a stub edit is a fingerprint-definition change).
        with_xilinx_stubs: true,
    };
    let stubs_sha = svelab::sha256_bytes(svelab::XILINX_STUBS.as_bytes());
    let netlist = svelab::svelab_netlist_hash(&env, &project, &manifest.top, &manifest.sources)?;
    let ldid = logical_design_id_from(
        &netlist,
        &manifest.data_leaves,
        &manifest.top,
        &manifest.part,
        Some(&stubs_sha),
    )?;
    println!(
        "[vault] logical_design_id {}… (hasher={})",
        &ldid[..16],
        svelab::HASHER
    );

    let vault = Vault::of(&project);
    vault.record_design(
        &ldid,
        &json!({
            "schema": 1,
            "hasher": svelab::HASHER,
            "netlist_sha256": netlist,
            "xilinx_stubs_sha256": stubs_sha,
            "sources": manifest.sources,
            "data_leaves": manifest.data_leaves.iter().cloned().collect::<BTreeMap<_, _>>(),
            "top": manifest.top,
            "part": manifest.part,
        }),
    )?;

    let sstore = sstore_bin(home)?;
    let me = std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    // the floorplan the engine keys: the CLI's, else the plan default. A mono-only collect
    // never resolves it, so plan-less designs stay collectable.
    let fp_path = || -> Result<std::path::PathBuf, String> {
        match floorplan {
            Some(f) => Ok(std::path::PathBuf::from(crate::arbitrate::resolve_floorplan(f)?)),
            None => plan_default_floorplan(&project, manifest.plan.as_deref()),
        }
    };

    let mut jobs: Vec<OracleJob> = Vec::new();
    let mut failed: Vec<String> = Vec::new();

    // ── PHASE 1: builds, strictly serial (runtime rows are measured data) ───────────────
    for def in selected {
        let label = def.label.as_str();
        let fp = if needs(&def, "floorplan") { Some(fp_path()?) } else { None };
        let query = |attest: bool| super::adapter::PointQuery {
            flow: &def.flow,
            part: &manifest.part,
            project: &project,
            top: &manifest.top,
            floorplan: fp.as_deref(),
            fp_scope: fp_scope.filter(|_| needs(&def, "fp_scope")),
            point: Some(label),
            knobs,
            attest,
        };
        // ── idempotence: predict the build id BEFORE building. The identity comes from
        // the environment the build will attest; drift is a hard error below, so a skip
        // never rests on a stale prediction.
        let predicted = super::adapter::point(home, &query(false))?;
        let tcid = toolchain_runtime_config_id(&super::adapter::runtime_config(&predicted));
        let options =
            super::auto::option_point(predicted.options.clone(), Toolchains::Opensstore, yflags.as_deref());
        let bid = build_id(&ldid, &tcid, &options);
        let state = point_state(&vault.build_dir(&ldid, &bid));
        if !remeasure && state != PointState::Empty {
            println!(
                "[vault] {label}: {state:?} (build {}…) — skipping; --remeasure appends a fresh run",
                &bid[..16]
            );
            continue;
        }
        println!("[vault] ── {label}: shortshift build --flow {} ──", def.flow);

        let t0 = Instant::now();
        let mut cmd = Command::new(&me);
        cmd.args(["build", "--toolchain", "opensstore", "--flow", &def.flow]);
        // --cache glue = the WARM "glue edited" user profile for bind
        // points: frontend + glue re-derive, the gen store keeps serving cached
        // partitions. The child clears it and stamps the row.
        if def.flow == "bind" {
            cmd.args(["--cache", "glue"]);
        }
        if let Some(s) = fp_scope.filter(|_| needs(&def, "fp_scope")) {
            cmd.args(["--fp-scope", s]);
        }
        cmd.arg("--project").arg(&project).current_dir(&home.root);
        for (k, v) in params {
            cmd.arg("--param").arg(format!("{k}={v}"));
        }
        if let Some(f) = floorplan.filter(|_| needs(&def, "floorplan")) {
            cmd.arg("--floorplan").arg(f);
        }
        cmd.envs(&predicted.env);
        let status = cmd
            .status()
            .map_err(|e| format!("cannot spawn shortshift build: {e}"))?;
        let wall_s = t0.elapsed().as_secs_f64();
        if !status.success() {
            // The child already recorded the failed attempt on this point: an engine
            // failure is a RESULT, not a reason to abandon the sweep. A fatal point
            // fails the collect at the end, after the other points' oracle readings.
            println!(
                "[vault] {label}: build FAILED (rc={:?}) — recorded as a failed run; continuing",
                status.code()
            );
            if def.fatal {
                failed.push(format!("{label} (rc={:?})", status.code()));
            }
            continue;
        }
        if def.child_records {
            // The child wrote the complete record. Check it landed on the predicted
            // build (identity drift is a hard error, never a silently split point),
            // then queue the oracle.
            if Vault::runtime_paths(&vault.build_dir(&ldid, &bid)).is_empty() {
                return Err(format!(
                    "{label} build succeeded but its record is not at the predicted build \
                     {}… — identity drifted between prediction and the child's own \
                     derivation; refusing to measure an unaddressed point",
                    &bid[..16]
                ));
            }
            let attested = super::adapter::point(home, &query(true))?;
            if let Some(o) = attested.oracle {
                jobs.push(OracleJob {
                    bid: bid.clone(),
                    label: label.to_string(),
                    dir: o.dir,
                    fasm: o.fasm,
                    top: o.top,
                    prefix: o.prefix,
                });
            }
            continue;
        }

        // ── the build's own record of what ran ─────────────────────────────────────────
        let attested = super::adapter::point(home, &query(true))?;
        let config = super::adapter::runtime_config(&attested);
        if toolchain_runtime_config_id(&config) != tcid {
            return Err(format!(
                "toolchain identity drifted mid-collect: probe predicted {tcid} but the \
                 build attests {} — rerun the sweep",
                toolchain_runtime_config_id(&config)
            ));
        }
        if attested.options != predicted.options {
            return Err(format!(
                "option point drifted mid-collect: probe predicted {} but the build attests \
                 {} — rerun the sweep",
                predicted.options, attested.options
            ));
        }
        vault.record_build(
            &ldid,
            &bid,
            &json!({
                "schema": 1,
                "logical_design_id": ldid,
                "toolchain_runtime_config_id": tcid,
                "toolchain": attested.toolchain,
                "toolchain_runtime_config": attested.runtime_config,
                "options": options,
            }),
        )?;
        let now = epoch_ms();
        let mut row = json!({
            "schema": 1,
            "machine": machine_profile(),
            "recorded_at_epoch_ms": now,
            "wall_s": wall_s,
        });
        if let Value::Object(m) = &mut row {
            m.extend(attested.extra.clone());
        }
        if let Some(slots) = super::auto::declared_build_slots() {
            row["build_slots"] = json!(slots);
        }
        // The child already pinned this point's artifacts and stamped its own row, but
        // THIS row is appended later, so it is the one the viewer reads. Stamp it too;
        // the pin is idempotent. Warn, never fail: the row is the measurement.
        if let Some(key) = &attested.artifact_key {
            match super::pin::pin_bind_artifacts(&project, &vault.artifacts_dir(&ldid), key) {
                Ok(p) => {
                    if let Some(rel) = &p.package {
                        row["artifact_package"] = json!(rel);
                    }
                    if !p.failures.is_empty() {
                        row["artifact_failures"] = json!(p.failures);
                    }
                }
                Err(e) => println!("[vault] WARNING: artifact pin lookup failed: {e}"),
            }
        }
        vault.append_runtime(&ldid, &bid, now, &row)?;
        println!("[vault] {label}: wall {wall_s:.3}s");
        if let Some(o) = attested.oracle {
            jobs.push(OracleJob {
                bid: bid.clone(),
                label: label.to_string(),
                dir: o.dir,
                fasm: o.fasm,
                top: o.top,
                prefix: o.prefix,
            });
        }
    }

    // ── PHASE 2: oracle readings, parallel — fmax is timing ANALYSIS, with no
    // wall-clock stake, so spare cores are free here (unlike the build phase).
    run_oracle_jobs(
        home,
        &sstore,
        &project,
        &vault,
        &ldid,
        &manifest.part,
        jobs,
        period,
        force_oracle,
        oracle_jobs,
        fidelity,
    )?;

    if !failed.is_empty() {
        return Err(format!(
            "{} point(s) failed (recorded as failed runs): {}",
            failed.len(),
            failed.join(", ")
        ));
    }
    println!(
        "[vault] sweep complete → {}",
        vault.design_dir(&ldid).display()
    );
    Ok(())
}

/// The openxc7 range: one point (the vanilla openxc7 docker flow — versions pinned by
/// the image, whose id is the toolchain identity). Same design fingerprint, same oracle.
pub fn collect_openxc7(
    home: &ShortshiftHome,
    project: &Path,
    period: &str,
    force_oracle: bool,
    family: crate::chipdb::Family,
) -> Result<(), String> {
    let project = project
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;
    let yflags = crate::design_decl::DesignDecl::load(&project)?.yosys_flags;
    let mut manifest = design_manifest(&project, &BTreeMap::new())?;
    crate::images::openxc7_image(home, family)?;
    crate::chipdb::ensure_in(home, &manifest.part, family, false)?;
    // the oracle's data for the part (built on demand outside the xc7a50t) is resolved
    // before the build, so a part the oracle cannot time fails before any tool runs
    let sta = oracle_setup(home, &manifest.part)?;
    for (path, sha) in &mut manifest.data_leaves {
        *sha = data_leaf_sha256(&project.join(path.as_str()))?;
    }
    let env = svelab::SvelabEnv {
        image: crate::images::svelab_image(home),
        repo_root: crate::arbitrate::mount_root(&project, &manifest.sources),
        with_xilinx_stubs: true,
        in_image: false,
    };
    let stubs_sha = svelab::sha256_bytes(svelab::XILINX_STUBS.as_bytes());
    let netlist = svelab::svelab_netlist_hash(&env, &project, &manifest.top, &manifest.sources)?;
    let ldid = logical_design_id_from(
        &netlist,
        &manifest.data_leaves,
        &manifest.top,
        &manifest.part,
        Some(&stubs_sha),
    )?;
    println!(
        "[vault] logical_design_id {}… (hasher={})",
        &ldid[..16],
        svelab::HASHER
    );
    let vault = Vault::of(&project);
    vault.record_design(
        &ldid,
        &json!({
            "schema": 1,
            "hasher": svelab::HASHER,
            "netlist_sha256": netlist,
            "xilinx_stubs_sha256": stubs_sha,
            "sources": manifest.sources,
            "data_leaves": manifest.data_leaves.iter().cloned().collect::<BTreeMap<_, _>>(),
            "top": manifest.top,
            "part": manifest.part,
        }),
    )?;
    let sstore = sstore_bin(home)?;

    println!("[vault] ── openxc7: shortshift build --toolchain openxc7 ──");
    let me = std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    let t0 = Instant::now();
    let mut build = Command::new(&me);
    build.args(["build", "--toolchain", "openxc7", "--project"]).arg(&project);
    if family == crate::chipdb::Family::Legacy {
        build.args(["--flow", "legacy"]);
    }
    let status = build
        .current_dir(&home.root)
        .status()
        .map_err(|e| format!("cannot spawn shortshift build --toolchain openxc7: {e}"))?;
    let wall_s = t0.elapsed().as_secs_f64();
    if !status.success() {
        return Err(format!("openxc7 build failed (rc={:?})", status.code()));
    }
    // the image id pins yosys/nextpnr/prjxray versions — a content identity, not a human
    // version string (constant-configuration assumption, mod.rs) — plus a chipdb package
    let config = super::auto::openxc7_identity(home, &manifest.part, family)?;
    let tcid = toolchain_runtime_config_id(&config);
    let bid = build_id(&ldid, &tcid, &super::auto::option_point(json!({}), Toolchains::Openxc7, yflags.as_deref()));
    let fasm = format!("{}.fasm", manifest.top);
    let fasm_sha = data_leaf_sha256(&project.join(format!("build/openxc7/{fasm}")))?;
    vault.record_build(
        &ldid,
        &bid,
        &json!({
            "schema": 1,
            "logical_design_id": ldid,
            "toolchain_runtime_config_id": tcid,
            "toolchain": "openxc7",
            "toolchain_runtime_config": super::auto::openxc7_config_json(&config),
            "options": {},
        }),
    )?;
    let now = epoch_ms();
    let mut row = json!({
        "schema": 1,
        "machine": machine_profile(),
        "recorded_at_epoch_ms": now,
        "wall_s": wall_s,
        "fasm_sha256": fasm_sha,
    });
    if let Some(slots) = super::auto::declared_build_slots() {
        row["build_slots"] = json!(slots);
    }
    vault.append_runtime(&ldid, &bid, now, &row)?;
    println!("[vault] openxc7: wall {wall_s:.3}s");
    crate::opensstore_driver::write_config(home, &project)?;
    let (okey, reading) = artifact_oracle(
        &sstore,
        &project,
        "build/openxc7",
        &fasm,
        &manifest.top,
        "xc7",
        period,
        force_oracle,
        &sta,
    )?;
    vault.record_oracle(&ldid, &bid, &okey, std::slice::from_ref(&reading))?;
    println!(
        "[vault] openxc7: oracle class={} fmax={}",
        reading
            .get("fidelity_class")
            .and_then(Value::as_str)
            .unwrap_or("?"),
        match reading_fmax(&reading) {
            Some((f, clk)) => format!("{f:.2} MHz (clock {clk})"),
            None => "none (no trustworthy number for this class)".to_string(),
        }
    );
    println!(
        "[vault] sweep complete → {}",
        vault.design_dir(&ldid).display()
    );
    Ok(())
}

/// One build point's vault state. `Failed` = the newest runtime record is a failed
/// attempt (outcome:"failed") with no citable measurement — a KNOWN result, distinct
/// from `Empty` (never attempted): the sweep skips it like a measured point, and
/// --remeasure retries it. `Measured` = ≥1 ok runtime row AND ≥1 oracle reading with a
/// trustworthy fmax (memoized oracle failures don't satisfy — a skip must never hide a
/// missing number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointState {
    Empty,
    Failed,
    Measured,
}

fn point_state(build_dir: &Path) -> PointState {
    let runtime = Vault::runtime_paths(build_dir);
    let has_oracle_fmax = std::fs::read_dir(build_dir.join("oracle")).is_ok_and(|d| {
        d.flatten().any(|f| {
            Vault::read_json(&f.path()).ok().is_some_and(|v| {
                v.as_array()
                    .is_some_and(|h| h.iter().any(|r| reading_fmax(r).is_some()))
            })
        })
    });
    let latest_failed = runtime.last().is_some_and(|p| {
        Vault::read_json(p)
            .ok()
            .and_then(|v| v.get("outcome").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|o| o == "failed")
    });
    match (runtime.is_empty(), latest_failed, has_oracle_fmax) {
        (true, _, _) => PointState::Empty,
        (false, true, _) => PointState::Failed,
        (false, false, true) => PointState::Measured,
        // ok runtime but no citable oracle number yet — still a hole to re-pay
        (false, false, false) => PointState::Empty,
    }
}

/// The citable fmax of one oracle reading: the CRITICAL clock — min fmax across the
/// record's `clocks` (fmax is per-clock in the oracle record; a bare top-level fmax_mhz
/// does not exist). None when the class carries no number (cpu-blocked/failed).
fn reading_fmax(r: &Value) -> Option<(f64, String)> {
    r.get("clocks")?
        .as_array()?
        .iter()
        .filter_map(|c| {
            Some((
                c.get("fmax_mhz")?.as_f64()?,
                c.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string(),
            ))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The human display path. This is the ONLY place a derived cold-bind may ever appear
/// (stated given: cold-bind = gens-only + bind-only — derived below when BOTH halves
/// exist for one design; never stored, never computed by subtraction).
pub fn show(project: &Path) -> Result<(), String> {
    let project = project
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;
    let vault = Vault::of(&project);
    let pairs = vault.list();
    if pairs.is_empty() {
        // a design recorded before any build completes is still worth showing —
        // "(empty)" when design.json exists would just be wrong.
        let mut designs: Vec<_> = std::fs::read_dir(project.join(".vault"))
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        designs.sort();
        if designs.is_empty() {
            println!("(empty vault at {})", project.join(".vault").display());
        }
        for ldid in designs {
            let d = Vault::read_json(&vault.design_dir(&ldid).join("design.json"))?;
            println!(
                "design {}…  top={} (no builds recorded yet)",
                &ldid[..16],
                d.get("top").and_then(Value::as_str).unwrap_or("?"),
            );
        }
        return Ok(());
    }
    let mut last_design = String::new();
    // (latest gens-only wall, [(bind style, latest wall)]) for the design being printed
    let mut cold_halves: (Option<f64>, Vec<(String, f64)>) = (None, Vec::new());
    let print_cold = |halves: &(Option<f64>, Vec<(String, f64)>)| {
        if let (Some(g), styles) = halves {
            for (style, b) in styles {
                println!(
                    "  derived cold-bind ({style}): gens {g:.3}s + bind {b:.3}s = {:.3}s \
                     (stated given — display-only, never stored)",
                    g + b
                );
            }
        }
    };
    for (ldid, bid) in pairs {
        if ldid != last_design {
            print_cold(&cold_halves);
            cold_halves = (None, Vec::new());
            let d = Vault::read_json(&vault.design_dir(&ldid).join("design.json"))?;
            println!(
                "design {}…  top={} part={} hasher={}",
                &ldid[..16],
                d.get("top").and_then(Value::as_str).unwrap_or("?"),
                d.get("part").and_then(Value::as_str).unwrap_or("?"),
                d.get("hasher").and_then(Value::as_str).unwrap_or("?"),
            );
            last_design = ldid.clone();
        }
        let bdir = vault.build_dir(&ldid, &bid);
        let b = Vault::read_json(&bdir.join("build.json"))?;
        let opts = b.get("options").cloned().unwrap_or(Value::Null);
        let runtimes = Vault::runtime_paths(&bdir);
        let runtime = match runtimes.last() {
            Some(p) => Vault::read_json(p)?,
            None => Value::Null,
        };
        let mut oracle_bits: Vec<String> = Vec::new();
        {
            for path in Vault::json_paths(&bdir.join("oracle")) {
                let h = Vault::read_json(&path)?;
                let r = match &h {
                    Value::Array(a) => a.last().cloned().unwrap_or(Value::Null),
                    v => v.clone(),
                };
                let fmax = match reading_fmax(&r) {
                    Some((f, _)) => format!("{f:.2} MHz"),
                    None => "none".to_string(),
                };
                let period = r
                    .get("clocks")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("period_ns"))
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                oracle_bits.push(format!(
                    "fmax={fmax} ({}, period={period}ns, {} reading(s))",
                    r.get("fidelity_class")
                        .and_then(Value::as_str)
                        .unwrap_or("?"),
                    match &h {
                        Value::Array(a) => a.len(),
                        _ => 1,
                    },
                ));
            }
        }
        // gather the cold-bind halves as we walk (design-scoped; printed at design end)
        {
            let wall = runtime.get("wall_s").and_then(Value::as_f64);
            let mode = opts.get("mode").and_then(Value::as_str).unwrap_or("");
            if let Some(w) = wall {
                if mode == "gens-only" {
                    cold_halves.0 = Some(w);
                } else if mode == "bind-only" {
                    let style = opts
                        .get("bind_style")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string();
                    cold_halves.1.push((style, w));
                }
            }
        }
        println!(
            "  build {}…  {} {}  wall={}s ({} runs)  oracle: {}",
            &bid[..16],
            b.get("toolchain").and_then(Value::as_str).unwrap_or("?"),
            opts,
            runtime
                .get("wall_s")
                .map(|v| format!("{:.3}", v.as_f64().unwrap_or(0.0)))
                .unwrap_or("?".into()),
            runtimes.len(),
            if oracle_bits.is_empty() {
                "(none)".to_string()
            } else {
                oracle_bits.join("; ")
            },
        );
    }
    print_cold(&cold_halves);
    Ok(())
}

#[cfg(test)]
#[path = "../tests/vault_collect_tests.rs"]
mod tests;
