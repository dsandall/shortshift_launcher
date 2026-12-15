//! vault export — the manifest states recorded facts, verbatim and complete.

use super::*;
use serde_json::json;

fn write(path: &std::path::Path, v: &serde_json::Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec_pretty(v).unwrap()).unwrap();
}

fn tmp_example(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir()
        .join("ss-vault-export-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn manifest_projects_recorded_rows() {
    let ex = tmp_example("rows");
    let v = ex.join(".vault/LDID1");
    write(
        &v.join("design.json"),
        &json!({"top": "farm_top", "part": "xc7"}),
    );
    write(
        &v.join("params.json"),
        &json!({"params": {"core": "otter", "n": "2"}}),
    );
    let b = v.join("builds/BID1");
    write(
        &b.join("build.json"),
        &json!({
            "toolchain": "opensstore",
            "toolchain_runtime_config_id": "TC1",
            "options": {"mode": "bind-only", "bind_style": "placement-only",
                        "floorplan": "FPKEY1"},
        }),
    );
    // two runtime records: the manifest must surface the NEWEST as latest_run
    write(
        &b.join("runtime/100.json"),
        &json!({"wall_s": 1.0, "floorplan_path": "old/path.json"}),
    );
    write(
        &b.join("runtime/200.json"),
        &json!({"wall_s": 2.0, "floorplan_path": "examples/x/floorplans/a/b.json",
                "artifact_package": "actions/bind/K1"}),
    );
    write(
        &v.join("artifacts/actions/bind/K1/floorplan.resolved.json"),
        &json!({"gen_regions": {"core1": {}, "core0": {}}}),
    );
    write(
        &b.join("oracle/OK1.json"),
        &json!([{"fmax_mhz": 40.0}, {"fmax_mhz": 41.5}]),
    );

    let m = manifest(&ex).unwrap();
    let d = &m["designs"][0];
    assert_eq!(d["logical_design_id"], "LDID1");
    assert_eq!(d["params"]["n"], "2");
    let bld = &d["builds"][0];
    assert_eq!(bld["flow"], "split");
    assert_eq!(bld["runs"], 2);
    assert_eq!(bld["latest_run"]["wall_s"], 2.0);
    assert_eq!(bld["floorplan"]["content_key"], "FPKEY1");
    assert_eq!(
        bld["floorplan"]["recorded_path"],
        "examples/x/floorplans/a/b.json"
    );
    assert_eq!(bld["pinned_regions"], json!(["core0", "core1"]));
    assert_eq!(bld["oracle"][0]["readings"], 2);
    assert_eq!(bld["oracle"][0]["latest"]["fmax_mhz"], 41.5);
    let _ = std::fs::remove_dir_all(&ex);
}

#[test]
fn flow_vocabulary_matches_the_stats_pages() {
    for (tc, mode, style, want) in [
        ("vivado", None, None, Some("vivado")),
        (
            "opensstore",
            Some("monolithic"),
            None,
            Some("opensstore-mono"),
        ),
        ("opensstore", Some("gens-only"), None, Some("gens")),
        (
            "opensstore",
            Some("bind-only"),
            Some("placement-only"),
            Some("split"),
        ),
        (
            "opensstore",
            Some("bind-only"),
            Some("routing-reuse"),
            Some("split-reuse"),
        ),
        (
            "opensstore",
            Some("bind-only"),
            Some("fuzzy-routing"),
            Some("split-reuse-fuzzy"),
        ),
        ("openxc7", None, None, None),
    ] {
        let mut o = serde_json::Map::new();
        if let Some(m) = mode {
            o.insert("mode".into(), json!(m));
        }
        if let Some(s) = style {
            o.insert("bind_style".into(), json!(s));
        }
        assert_eq!(
            flow_of(Some(tc), &serde_json::Value::Object(o)),
            want,
            "{tc} {mode:?} {style:?}"
        );
    }
}

#[test]
fn unnameable_builds_export_with_null_flow_never_dropped() {
    let ex = tmp_example("nullflow");
    let v = ex.join(".vault/LDID2");
    write(&v.join("design.json"), &json!({"top": "t"}));
    write(
        &v.join("builds/BIDX/build.json"),
        &json!({"toolchain": "openxc7", "options": {}}),
    );
    let m = manifest(&ex).unwrap();
    let bld = &m["designs"][0]["builds"][0];
    assert_eq!(bld["flow"], serde_json::Value::Null);
    assert_eq!(bld["toolchain"], "openxc7");
    let _ = std::fs::remove_dir_all(&ex);
}
