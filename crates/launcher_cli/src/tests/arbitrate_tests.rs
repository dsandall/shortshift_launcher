//! arbitrate tests — the composed invocations are PINNED: a change here changes what
//! every ss build actually runs, and must be a visible decision.

use super::*;
use crate::design_decl::DesignDecl;
use crate::toolchain_stubs::Toolchains;

fn home() -> ShortshiftHome {
    ShortshiftHome {
        root: PathBuf::from("/home/x/.shortshift"),
    }
}

/// A home holding the A50T chipdb package (openxc7 compose requires it).
fn home_a50t() -> ShortshiftHome {
    // a fresh dir per call: tests run in parallel and scratch() clears its dir
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let home = ShortshiftHome { root: crate::testutil::scratch(&format!("a50t-home-{n}")) };
    let dir = crate::chipdb::dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("xc7a50tcpg236.bin"), "db").unwrap();
    std::fs::write(dir.join("xc7a50tcpg236.sha256"), "a5").unwrap();
    // and the himbaechel family's die package (the openxc7 default engine)
    let hb = crate::chipdb::family_dir(&home, crate::chipdb::Family::Himbaechel);
    std::fs::create_dir_all(&hb).unwrap();
    std::fs::write(hb.join("xc7a50t.bin"), "db").unwrap();
    std::fs::write(hb.join("xc7a50t.sha256"), "a5").unwrap();
    home
}

fn decl() -> DesignDecl {
    DesignDecl::parse(
        "[design]\ntop = \"t\"\nsources = [\"a.v\", \"b.v\"]\nxdc = \"basys3.xdc\"\nplan = \"split_flow.json\"\n",
        "test",
    )
    .unwrap()
}

fn project() -> PathBuf {
    PathBuf::from("/home/x/.shortshift/examples/ex1")
}

#[test]
fn opensstore_defaults_to_bind() {
    let p = compose(&home(), Toolchains::Opensstore, None, None, None, &project(), &decl()).unwrap();
    assert_eq!(p.target, "opensstore-bind", "opensstore defaults to its split flow");
}

#[test]
fn bind_flow_composes_hub_plus_module_gen() {
    let p = compose(
        &home(),
        Toolchains::Opensstore,
        Some("bind"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(
        p.makefiles,
        vec![PathBuf::from(
            "/home/x/.shortshift/modules/opensstore/split_flow/module_gen.mk"
        )],
        "self-contained — module_gen.mk alone, no hub"
    );
    assert_eq!(p.target, "opensstore-bind");
    assert!(p.vars.contains(&("TOP".into(), "t".into())));
    assert!(
        p.vars
            .contains(&("DESIGN_SOURCES".into(), "a.v b.v".into()))
    );
    assert!(
        p.vars
            .contains(&("FRONTEND_PLAN_JSON".into(), "split_flow.json".into()))
    );
    assert!(p.vars.contains(&("PART".into(), "xc7a50tcpg236-1".into())));
    // explicit flow spells the same plan
    let q = compose(
        &home(),
        Toolchains::Opensstore,
        Some("bind"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p, q);
}

#[test]
fn gens_flow_targets_opensstore_gens() {
    let p = compose(
        &home(),
        Toolchains::Opensstore,
        Some("gens"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p.target, "opensstore-gens");
}

#[test]
fn resolve_floorplan_absolutizes_and_hard_errors_on_missing() {
    // real files: the resolver canonicalizes, so it needs a filesystem. The path is
    // TRANSPORT only — the vault keys the floorplan by its engine-computed content key —
    // so any location is legal; only a missing file refuses (catch the typo pre-build).
    let tmp = std::env::temp_dir().join(format!("ss-fp-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("anywhere.json"), "{}").unwrap();

    let got = resolve_floorplan(&tmp.join("anywhere.json").display().to_string()).unwrap();
    assert!(
        std::path::Path::new(&got).is_absolute() && got.ends_with("anywhere.json"),
        "{got}"
    );
    // a missing file is a hard error BEFORE any build
    let err = resolve_floorplan(&tmp.join("nope.json").display().to_string()).unwrap_err();
    assert!(err.contains("--floorplan"), "{err}");

    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn floorplan_override_sets_absolute_floorplan_json_var() {
    for flow in ["bind", "gens"] {
        let p = compose(
            &home(),
            Toolchains::Opensstore,
            Some(flow),
            Some("floorplans/n3.json"),
            None,
            &project(),
            &decl(),
        )
        .unwrap();
        // absolutized against the project (make's cwd-independent) and fed to sstore --floorplan
        assert!(p.vars.contains(&(
            "FLOORPLAN_JSON".into(),
            "/home/x/.shortshift/examples/ex1/floorplans/n3.json".into()
        )));
    }
    // no --floorplan → no FLOORPLAN_JSON (the plan's floorplan_json default stands)
    let d = compose(
        &home(),
        Toolchains::Opensstore,
        Some("bind"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert!(!d.vars.iter().any(|(k, _)| k == "FLOORPLAN_JSON"));
}

#[test]
fn mono_flow_computes_the_docker_mounts() {
    let p = compose(
        &home(),
        Toolchains::Opensstore,
        Some("mono"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p.target, "opensstore-docker");
    assert_eq!(
        p.makefiles,
        vec![PathBuf::from(
            "/home/x/.shortshift/modules/opensstore/split_flow/opensstore.mk"
        )],
        "mono = the submodule's own opensstore.mk"
    );
    assert!(
        p.vars
            .contains(&("SHORTSHIFT_ARBITRATED".into(), "1".into())),
        "mono carries the arbitration gate var"
    );
    assert!(
        p.vars
            .contains(&("OPENSSTORE_DOCKER_ROOT".into(), "/home/x/.shortshift".into()))
    );
    assert!(p.vars.contains(&(
        "OPENSSTORE_DOCKER_WORKDIR".into(),
        "/repo/examples/ex1".into()
    )));
}

#[test]
fn mono_fp_flow_composes_the_constrained_mono_invocation() {
    let p = compose(
        &home(),
        Toolchains::Opensstore,
        Some("mono-fp"),
        None,
        Some("union"),
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p.target, "opensstore-mono-fp");
    assert_eq!(
        p.makefiles,
        vec![PathBuf::from(
            "/home/x/.shortshift/modules/opensstore/split_flow/opensstore.mk"
        )]
    );
    assert!(
        p.vars
            .contains(&("FRONTEND_PLAN_JSON".into(), "split_flow.json".into()))
    );
    assert!(p.vars.contains(&("MONOFP_SCOPE".into(), "union".into())));
    assert!(
        p.vars
            .contains(&("SHORTSHIFT_ARBITRATED".into(), "1".into()))
    );
    assert!(
        p.vars
            .contains(&("OPENSSTORE_DOCKER_ROOT".into(), "/home/x/.shortshift".into())),
        "yosys + bitgen still run in the pinned image"
    );
    // confine_rest travels by env, never as a make var (the vault point derivation
    // and the hook must read the same value)
    assert!(!p.vars.iter().any(|(k, _)| k.contains("CONFINE")));
}

#[test]
fn mono_fp_requires_scope_and_plan_defaults_knob_and_validates_spellings() {
    let e = |flow: Option<&str>, scope: Option<&str>, _cr: Option<&str>, d: &DesignDecl| {
        compose(
            &home(),
            Toolchains::Opensstore,
            flow,
            None,
            scope,
            &project(),
            d,
        )
        .unwrap_err()
    };
    let d = decl();
    assert!(e(Some("mono-fp"), None, Some("outside"), &d).contains("--fp-scope"));
    assert!(
        e(Some("mono-fp"), Some("everywhere"), Some("outside"), &d).contains("unknown --fp-scope")
    );
    let defaulted = compose(
        &home(),
        Toolchains::Opensstore,
        Some("mono-fp"),
        None,
        Some("union"),
        &project(),
        &d,
    )
    .unwrap();
    assert_eq!(defaulted.target, "opensstore-mono-fp");
    // confine_rest spellings are the engine's to validate (sstore vault point, the hook)
    let mut no_plan = decl();
    no_plan.plan = None;
    assert!(e(Some("mono-fp"), Some("union"), Some("outside"), &no_plan).contains("plan"));
    // --fp-scope anywhere else is unplanned
    assert!(e(Some("bind"), Some("union"), None, &d).contains("mono-fp option"));
    assert!(e(Some("mono"), Some("union"), None, &d).contains("mono-fp option"));
}

#[test]
fn split_flow_without_plan_is_a_hard_error() {
    let mut d = decl();
    d.plan = None;
    let err = compose(
        &home(),
        Toolchains::Opensstore,
        Some("bind"),
        None,
        None,
        &project(),
        &d,
    )
    .unwrap_err();
    assert!(err.contains("[design] plan"), "{err}");
    // ...but mono doesn't need one
    compose(
        &home(),
        Toolchains::Opensstore,
        Some("mono"),
        None,
        None,
        &project(),
        &d,
    )
    .unwrap();
}

#[test]
fn openxc7_and_vivado_single_flows() {
    let p = compose(
        &home_a50t(),
        Toolchains::Openxc7,
        None,
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p.target, "openxc7-docker");
    let p = compose(
        &home(),
        Toolchains::Vivado,
        None,
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap();
    assert_eq!(p.target, "vivado");
    let err = compose(
        &home(),
        Toolchains::Opensstore,
        Some("warp"),
        None,
        None,
        &project(),
        &decl(),
    )
    .unwrap_err();
    assert!(err.contains("warp"), "{err}");
}

#[test]
fn params_without_prepare_hard_error_and_overlay_semantics() {
    let d = decl(); // no prepare declared
    let params: BTreeMap<_, _> = [("n".to_string(), "2".to_string())].into();
    let err = run_prepare(&project(), &d, &params, None).unwrap_err();
    assert!(err.contains("no [design] prepare"), "{err}");
    // overlay: present keys replace, absent keys keep the declaration
    let over = overlay_prepared(&d, "plan = \"split_flow.n2.json\"\n", "x").unwrap();
    assert_eq!(over.plan.as_deref(), Some("split_flow.n2.json"));
    assert_eq!(over.top, "t");
    assert_eq!(over.sources, vec!["a.v", "b.v"]);
    let err = overlay_prepared(&d, "plann = \"typo\"\n", "x").unwrap_err();
    assert!(
        err.contains("plann") || err.contains("unknown field"),
        "{err}"
    );
}

#[test]
fn mount_root_covers_project_parent_and_sibling_sources() {
    let p = Path::new("/w/examples/cpu_farm");
    assert_eq!(mount_root(p, &["a.sv".into()]), PathBuf::from("/w/examples"));
    assert_eq!(
        mount_root(p, &["../riscv-otter/x.sv".into(), "b.sv".into()]),
        PathBuf::from("/w/examples")
    );
    assert_eq!(mount_root(p, &["../../lib/y.sv".into()]), PathBuf::from("/w"));
    assert_eq!(mount_root(p, &["/opt/ip/z.v".into()]), PathBuf::from("/"));
}

#[test]
fn openxc7_plan_mounts_the_project_parent() {
    let p = compose(&home_a50t(), Toolchains::Openxc7, None, None, None, &project(), &decl())
        .unwrap();
    assert!(
        p.vars
            .iter()
            .any(|(k, v)| k == "OPENXC7_MOUNT_ROOT" && v == "/home/x/.shortshift/examples"),
        "{:?}",
        p.vars
    );
}

#[test]
fn yosys_flags_reach_yosys_flows_and_not_vivado() {
    let d = DesignDecl::parse(
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\nxdc = \"x.xdc\"\nplan = \"p.json\"\n[yosys]\nflags = \"-nodsp\"\n",
        "t",
    )
    .unwrap();
    let has = |p: &BuildPlan, k: &str| p.vars.iter().any(|(a, b)| a == k && b == "-nodsp");
    for (tc, flow) in [(Toolchains::Openxc7, None), (Toolchains::Opensstore, Some("mono")), (Toolchains::Opensstore, Some("bind"))] {
        let p = compose(&home_a50t(), tc, flow, None, None, &project(), &d).unwrap();
        assert!(has(&p, "YOSYS_EXTRA_FLAGS") && has(&p, "SPLIT_GEN_SYNTH_FLAGS"), "{tc:?} {flow:?}");
    }
    let v = compose(&home(), Toolchains::Vivado, None, None, None, &project(), &d).unwrap();
    assert!(!has(&v, "YOSYS_EXTRA_FLAGS") && !has(&v, "SPLIT_GEN_SYNTH_FLAGS"));
}

fn k480t_decl() -> DesignDecl {
    DesignDecl::parse(
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\nxdc = \"k.xdc\"\npart = \"xc7k480tffg1156-2\"\n",
        "test",
    )
    .unwrap()
}

#[test]
fn a_480t_openxc7_build_needs_its_chipdb_package_and_runs_bitfix() {
    use crate::chipdb::Family;
    let home = ShortshiftHome { root: crate::testutil::scratch("k480t-home") };
    let compose_k = |h: &ShortshiftHome, flow: Option<&str>| {
        compose(h, Toolchains::Openxc7, flow, None, None, &project(), &k480t_decl())
    };
    assert!(compose_k(&home, None).unwrap_err().contains("shortshift chipdb install xc7k480tffg1156-2`"));
    // himbaechel (the default): the die's package in its family dir
    let hb = crate::chipdb::family_dir(&home, Family::Himbaechel);
    std::fs::create_dir_all(&hb).unwrap();
    std::fs::write(hb.join("xc7k480t.bin"), "db").unwrap();
    std::fs::write(hb.join("xc7k480t.sha256"), "abc").unwrap();
    let p = compose_k(&home, None).unwrap();
    let var = |p: &BuildPlan, k: &str| p.vars.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
    assert_eq!(var(&p, "OPENXC7_CHIPDB_HOST"), Some(hb.display().to_string()));
    assert_eq!(var(&p, "OPENXC7_ENGINE").as_deref(), Some("himbaechel"));
    assert_eq!(var(&p, "OPENXC7_DIE").as_deref(), Some("xc7k480t"));
    assert!(var(&p, "OPENXC7_BIT_FIXUP").unwrap().ends_with("bitfix --part xc7k480tffg1156-2"));
    assert_eq!(var(&p, "PART").as_deref(), Some("xc7k480tffg1156-2"));
    // --flow legacy: the device's package in the legacy dir, and bitfix all the same
    assert!(compose_k(&home, Some("legacy")).unwrap_err().contains("--legacy"));
    let dir = crate::chipdb::dir(&home);
    std::fs::write(dir.join("xc7k480tffg1156.bin"), "db").unwrap();
    std::fs::write(dir.join("xc7k480tffg1156.sha256"), "abc").unwrap();
    let l = compose_k(&home, Some("legacy")).unwrap();
    assert_eq!(var(&l, "OPENXC7_CHIPDB_HOST"), Some(dir.display().to_string()));
    assert_eq!(var(&l, "OPENXC7_ENGINE").as_deref(), Some("legacy"));
    assert!(var(&l, "OPENXC7_BIT_FIXUP").is_some());
    assert!(compose_k(&home, Some("mono")).unwrap_err().contains("openxc7 | legacy"));
    // the a50t needs its package too, and no bitfix
    assert!(compose(&home, Toolchains::Openxc7, None, None, None, &project(), &decl())
        .unwrap_err()
        .contains("chipdb install xc7a50tcpg236-1"));
    std::fs::write(hb.join("xc7a50t.bin"), "db").unwrap();
    std::fs::write(hb.join("xc7a50t.sha256"), "a5").unwrap();
    let a = compose(&home, Toolchains::Openxc7, None, None, None, &project(), &decl()).unwrap();
    assert!(a.vars.iter().any(|(k, _)| k == "OPENXC7_CHIPDB_HOST"));
    assert!(!a.vars.iter().any(|(k, _)| k == "OPENXC7_BIT_FIXUP"));
}

#[test]
fn opensstore_refuses_kintex7_until_the_himbaechel_rebase() {
    let err = compose(&home(), Toolchains::Opensstore, None, None, None, &project(), &k480t_decl())
        .unwrap_err();
    assert!(err.contains("Kintex-7") && err.contains("himbaechel"), "{err}");
}

#[test]
fn opensstore_builds_other_artix7_parts_with_their_part() {
    let a100t = DesignDecl::parse(
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\nxdc = \"a.xdc\"\n\
         plan = \"split_flow.json\"\npart = \"xc7a100tcsg324-1\"\n",
        "test",
    )
    .unwrap();
    let p = compose(&home(), Toolchains::Opensstore, None, None, None, &project(), &a100t)
        .unwrap();
    assert!(
        p.vars.iter().any(|(k, v)| k == "PART" && v == "xc7a100tcsg324-1"),
        "{:?}",
        p.vars
    );
}
