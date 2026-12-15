use crate::adapter::*;
use crate::execution::*;
use serde_json::json;

#[test]
fn execution_config_round_trips_runtime_toml() {
    let text = r#"
[execution]
workspace = "/repo"
in_image_id = "sha256:abc"

[tools.yosys]
backend = "native"
binary = "/usr/local/bin/yosys"

[tools.fasm2frames]
backend = "native"
binary = "/usr/local/bin/fasm2frames"
python = "/usr/bin/python3"

[data]
chipdb = "/opt/chipdb"
prjxray_db = "/opt/db"
"#;
    let cfg: ExecutionConfig = toml::from_str(text).unwrap();
    cfg.validate().unwrap();
    assert_eq!(cfg.tools["fasm2frames"].python.as_deref(), Some("/usr/bin/python3"));
    let again: ExecutionConfig = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(cfg, again);
}

#[test]
fn execution_config_rejects_container_tools_in_image() {
    let mut cfg = ExecutionConfig {
        execution: Execution { workspace: "/repo".into(), in_image_id: Some("x".into()) },
        tools: [("yosys".to_string(), Tool::container(Some("img")))].into(),
        data: Default::default(),
        container: None,
        release: None,
    };
    assert!(cfg.validate().unwrap_err().contains("in_image_id"));
    cfg.tools.insert("yosys".into(), Tool { binary: None, ..Tool::native("x", None) });
    assert!(cfg.validate().unwrap_err().contains("requires a `binary`"));
}

#[test]
fn describe_keeps_the_knob_wire_shape_and_passes_the_surface_through() {
    let d: Describe = serde_json::from_value(json!({
        "schema": 1,
        "toolchain": "t",
        "knobs": [{"name": "k", "env": "K", "scope": "bind", "keyed": "keyed",
                   "kind": {"enum": {"values": ["a", "b"], "default": "a"}}, "doc": "d"}],
        "points": [{"label": "p", "flow": "bind", "stock": true}],
        "modes": ["m"],
    }))
    .unwrap();
    assert_eq!(d.knob("k").unwrap().keyed, Keyed::Keyed);
    assert_eq!(d.surface["modes"], json!(["m"]));
    let back = serde_json::to_value(&d).unwrap();
    assert_eq!(back["knobs"][0]["kind"], json!({"enum": {"values": ["a", "b"], "default": "a"}}));
}

#[test]
fn a_runtime_config_hashes_with_its_toolchain_name() {
    let r: PointRecord = serde_json::from_value(json!({
        "schema": 1, "toolchain": "t", "runtime_config": {"image_id": "i"}, "options": {}
    }))
    .unwrap();
    assert_eq!(r.canonical_runtime_config(), json!({"toolchain": "t", "image_id": "i"}));
}
