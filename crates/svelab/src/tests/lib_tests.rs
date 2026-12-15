//! svelab tests — hermetic over the pure parts; the docker-requiring elaboration path is
//! guarded and SKIPS VISIBLY when the host has no docker (never a silent pass).

use super::*;
use serde_json::json;

#[test]
fn sha256_matches_known_vector() {
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn canonical_hash_is_key_order_independent() {
    assert_eq!(
        canonical_hash(&json!({"a": 1, "b": 2})),
        canonical_hash(&json!({"b": 2, "a": 1}))
    );
}

#[test]
fn hdl_paths_recognized_case_insensitively() {
    for p in [
        "a.v",
        "a.sv",
        "a.vh",
        "a.svh",
        "a.svi",
        "a.vs",
        "RTL/TOP.SV",
    ] {
        assert!(is_hdl_path(p), "{p}");
    }
    for p in ["fw.bin", "prog.hex", "top.xdc", "a.svx", "sv"] {
        assert!(!is_hdl_path(p), "{p}");
    }
}

#[test]
fn strip_netlist_removes_src_recursively_and_hash_ignores_it() {
    // two "netlists" differing only in src attrs (source locations) and creator must
    // fingerprint identically — that IS the structure-only property.
    let mut a = json!({
        "creator": "yosys 0.38",
        "modules": {"top": {"cells": {"c1": {"type": "AND", "attributes": {"src": "a.sv:3"}}}}}
    });
    let mut b = json!({
        "creator": "yosys 0.99+different",
        "modules": {"top": {"cells": {"c1": {"type": "AND", "attributes": {"src": "a.sv:117"}}}}}
    });
    for v in [&mut a, &mut b] {
        if let serde_json::Value::Object(m) = v {
            m.remove("creator");
        }
        strip_netlist(v);
    }
    assert_eq!(canonical_hash(&a), canonical_hash(&b));
    // and a structural difference still separates
    let mut c = json!({
        "modules": {"top": {"cells": {"c1": {"type": "OR", "attributes": {}}}}}
    });
    strip_netlist(&mut c);
    assert_ne!(canonical_hash(&a), canonical_hash(&c));
}

#[test]
fn lower_cmd_spelling_is_pinned() {
    // The command string is part of what defines the fingerprint run; pin it so a drive-by
    // edit is a visible decision, not an accident.
    assert_eq!(
        lower_cmd("a.sv b.sv", "top", "--flag"),
        "yosys -q -l /out/y.log -p 'read_slang a.sv b.sv --top top --flag; write_json /out/ast.json'"
    );
}

#[test]
fn cwd_outside_repo_root_is_a_hard_error() {
    let env = SvelabEnv {
        image: SVELAB_IMAGE.into(),
        repo_root: "/definitely/not/a/prefix".into(),
        with_xilinx_stubs: false,
        in_image: false,
    };
    let err = svelab_netlist_hash(&env, Path::new("/tmp"), "top", &["a.sv".into()]).unwrap_err();
    assert!(err.contains("not under repo root"), "{err}");
}

/// The property the whole crate exists for, proven on real elaboration: comment/formatting
/// edits fingerprint IDENTICALLY, logic edits re-key. Ignored by default (needs docker +
/// the SVELAB image, whose yosys has read_slang built in).
/// Run: cargo test -- --ignored
#[test]
#[ignore = "integration: needs docker + SVELAB image; run with --ignored"]
fn real_elaboration_hashes_structure_not_comments() {
    let dir = std::env::temp_dir().join(format!("svelab-int-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "a.sv",
        "// a comment\nmodule top(input a, input b, output y);\n  assign y = a & b;\nendmodule\n",
    );
    write(
        "b.sv",
        "/* totally different\n   comments */ module top(input a,input b,output y);assign y=a&b;endmodule\n",
    );
    write(
        "c.sv",
        "module top(input a, input b, output y);\n  assign y = a | b; // OR, not AND\nendmodule\n",
    );
    let env = SvelabEnv {
        image: SVELAB_IMAGE.into(),
        repo_root: dir.clone(),
        with_xilinx_stubs: false,
        in_image: false,
    };
    let hash = |src: &str| svelab_netlist_hash(&env, &dir, "top", &[src.to_string()]).unwrap();
    let (a, b, c) = (hash("a.sv"), hash("b.sv"), hash("c.sv"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        a, b,
        "comment/formatting edits must fingerprint identically"
    );
    assert_ne!(a, c, "a logic change must re-key");
}

#[test]
fn no_sources_is_a_hard_error() {
    let env = SvelabEnv {
        image: SVELAB_IMAGE.into(),
        repo_root: "/tmp".into(),
        with_xilinx_stubs: false,
        in_image: false,
    };
    let err = svelab_netlist_hash(&env, Path::new("/tmp"), "top", &[]).unwrap_err();
    assert!(err.contains("no sources"), "{err}");
}

#[test]
fn params_render_sorted_g_flags() {
    let p = params_from_json(Some(&serde_json::json!({"SEED": 3, "MODE": "fast"}))).unwrap();
    assert_eq!(param_flags(&p), vec!["-G", "MODE=fast", "-G", "SEED=3"]);
    assert!(params_from_json(None).unwrap().is_empty());
}

#[test]
fn params_reject_unsafe_names_and_values() {
    for bad in [
        serde_json::json!({"1X": 1}),
        serde_json::json!({"X": "8'hFF"}),
        serde_json::json!({"X": "a b"}),
        serde_json::json!({"X": 1.5}),
        serde_json::json!({"X": true}),
        serde_json::json!([1]),
    ] {
        assert!(params_from_json(Some(&bad)).is_err(), "{bad}");
    }
}
