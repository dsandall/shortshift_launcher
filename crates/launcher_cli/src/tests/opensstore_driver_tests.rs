use super::*;
use crate::arbitrate::BuildPlan;

fn bind_plan() -> BuildPlan {
    BuildPlan {
        makefiles: vec![PathBuf::from("/h/modules/opensstore/split_flow/module_gen.mk")],
        target: "opensstore-bind".into(),
        vars: vec![
            ("TOP".into(), "top".into()),
            ("FLOORPLAN_JSON".into(), "/w/proj/fp/a.json".into()),
        ],
    }
}

#[test]
fn in_image_runtime_is_all_native_and_names_the_image() {
    let text = in_image_runtime_toml("sha256:abc", Engine::Legacy).unwrap();
    let cfg: ExecutionConfig = toml::from_str(text.lines().skip(1).collect::<Vec<_>>().join("\n").as_str()).unwrap();
    cfg.validate().unwrap();
    assert_eq!(cfg.execution.in_image_id.as_deref(), Some("sha256:abc"));
    assert_eq!(cfg.execution.workspace, PathBuf::from(in_image::WORKSPACE));
    let names: Vec<&str> = cfg.tools.keys().map(String::as_str).collect();
    assert_eq!(names, ["fasm2frames", "nextpnr", "xc7frames2bit", "yosys"]);
    assert_eq!(cfg.tools["fasm2frames"].python.as_deref(), Some(in_image::PYTHON));
}

#[test]
fn bind_argv_maps_paths_and_forwards_knobs() {
    let env = vec![
        ("SPLIT_BIND_FUZZY".to_string(), "1".to_string()),
        ("SPLIT_EMPTY".to_string(), String::new()),
        ("PATH".to_string(), "/usr/bin".to_string()),
        ("GEN_SEED".to_string(), "3".to_string()),
        ("OPENSSTORE_NEXTPNR_FLAGS".to_string(), "--seed 3".to_string()),
    ];
    let a = in_image_argv(
        Path::new("/h"),
        Path::new("/w/proj"),
        &bind_plan(),
        &[],
        "sha256:abc",
        Some("1000:1000"),
        &env,
        Engine::Legacy,
    )
    .unwrap();
    let s = a.join(" ");
    assert!(s.starts_with("run --rm --entrypoint make -u 1000:1000 -e HOME=/tmp"), "{s}");
    assert!(s.contains("-e SPLIT_BIND_FUZZY=1"), "{s}");
    assert!(s.contains("-e GEN_SEED=3") && a.contains(&"OPENSSTORE_NEXTPNR_FLAGS=--seed 3".to_string()), "{s}");
    assert!(!s.contains("SPLIT_EMPTY") && !s.contains("PATH="), "{s}");
    assert!(s.contains("-v /w:/repo/examples"), "{s}");
    assert!(s.contains("-w /repo/examples/proj sha256:abc"), "{s}");
    assert!(s.contains("-f /repo/modules/opensstore/split_flow/module_gen.mk opensstore-bind"), "{s}");
    assert!(s.contains("FLOORPLAN_JSON=/repo/examples/proj/fp/a.json"), "{s}");
    assert!(s.contains("SSTORE_BIN=/usr/local/bin/sstore"), "{s}");
    assert!(s.contains("SSTORE_RUNTIME_CONFIG=/repo/examples/proj/build/runtime.toml"), "{s}");
}

#[test]
fn mono_runs_the_native_recipe_in_image() {
    let plan = BuildPlan {
        makefiles: vec![PathBuf::from("/h/modules/opensstore/split_flow/opensstore.mk")],
        target: "opensstore-docker".into(),
        vars: vec![
            ("OPENSSTORE_DOCKER_ROOT".into(), "/h".into()),
            ("SHORTSHIFT_ARBITRATED".into(), "1".into()),
        ],
    };
    let a = in_image_argv(Path::new("/h"), Path::new("/w/proj"), &plan, &[], "id", None, &[], Engine::Legacy).unwrap();
    let s = a.join(" ");
    assert!(s.contains(" opensstore SHORTSHIFT_ARBITRATED=1"), "{s}");
    assert!(!s.contains("OPENSSTORE_DOCKER_ROOT"), "{s}");
    assert!(s.contains("SHORTSHIFT_DISTRIBUTION_BACKEND=binary"), "{s}");
    assert!(s.contains("OPENSSTORE_NEXTPNR_BIN=/usr/bin/nextpnr-xilinx"), "{s}");
    assert!(!s.contains("SSTORE_RUNTIME_CONFIG"), "{s}");
}

#[test]
fn mono_fp_runs_natively_in_image() {
    let mut plan = bind_plan();
    plan.target = "opensstore-mono-fp".into();
    let a = in_image_argv(Path::new("/h"), Path::new("/w/proj"), &plan, &[], "id", None, &[], Engine::Legacy)
        .unwrap();
    let s = a.join(" ");
    assert!(s.contains(" opensstore-mono-fp "), "{s}");
    assert!(s.contains("SHORTSHIFT_DISTRIBUTION_BACKEND=binary"), "{s}");
    assert!(!s.contains("SSTORE_RUNTIME_CONFIG"), "{s}");
}

#[test]
fn bind_knob_make_args_are_refused() {
    assert!(check_make_args(&["SPLIT_BIND_FUZZY=1".into()]).is_err());
    assert!(check_make_args(&["V=1".into()]).is_ok());
}

#[test]
fn the_engine_comes_from_the_image_identity() {
    let legacy = serde_json::json!({"schema": 1, "nextpnr_sha256": "x"});
    assert_eq!(Engine::of_identity(&legacy).unwrap(), Engine::Legacy);
    let hb = serde_json::json!({"schema": 1, "engine": "himbaechel"});
    assert_eq!(Engine::of_identity(&hb).unwrap(), Engine::Himbaechel);
    assert!(Engine::of_identity(&serde_json::json!({"engine": "x"})).is_err());
    assert_eq!(Engine::Himbaechel.image_key(), "opensstore-himbaechel");
    assert_eq!(Engine::Himbaechel.chipdb_file("xc7a35tcpg236-1"), "xc7a50t.bin");
    assert_eq!(Engine::Legacy.chipdb_file("xc7a35tcpg236-1"), "xc7a35tcpg236.bin");
}

#[test]
fn himbaechel_builds_mount_its_family_and_run_its_nextpnr() {
    let mut plan = bind_plan();
    plan.target = "opensstore-docker".into();
    let a = in_image_argv(Path::new("/h"), Path::new("/w/proj"), &plan, &[], "id", None, &[], Engine::Himbaechel)
        .unwrap();
    let s = a.join(" ");
    assert!(
        s.contains(&format!("-v /h/chipdb/{}:/opt/chipdb:ro", crate::chipdb::HIMBAECHEL_FAMILY)),
        "{s}"
    );
    assert!(s.contains("OPENSSTORE_ENGINE=himbaechel"), "{s}");
    assert!(s.contains("OPENSSTORE_NEXTPNR_BIN=/usr/local/bin/nextpnr-himbaechel"), "{s}");
    assert!(s.contains("OPENSSTORE_PRJXRAY_DB=/usr/share/himbaechel/prjxray-db"), "{s}");
    let text = in_image_runtime_toml("sha256:abc", Engine::Himbaechel).unwrap();
    assert!(text.contains("/usr/local/bin/nextpnr-himbaechel"), "{text}");
    assert!(text.contains("/usr/share/himbaechel/prjxray-db"), "{text}");
}

#[test]
fn a_project_directly_in_the_home_directory_maps_its_shortshift_home_intact() {
    // ~/rca: the project's parent (~) also holds the shortshift home (~/.shortshift)
    let m = PathMap { project_parent: "/home/ann".into(), home: "/home/ann/.shortshift".into() };
    assert_eq!(
        m.map("/home/ann/.shortshift/modules/opensstore/split_flow/opensstore.mk"),
        "/repo/modules/opensstore/split_flow/opensstore.mk"
    );
    assert_eq!(m.map("/home/ann/rca/build"), "/repo/examples/rca/build");
}
