//! model_tests — the vault's identity layer, hermetic (the sv-elab-running wrapper is
//! exercised only via its error paths here; real elaboration is covered by the svelab
//! crate + a docker-gated smoke test at the integration level). External test file
//! spliced as a submodule of model.rs (sstore's src/tests idiom).

use super::*;
use svelab::sha256_bytes;

fn leaves() -> Vec<(String, String)> {
    vec![
        ("fw/prog.bin".into(), sha256_bytes(b"\x00\x01\x02")),
        ("fw/data.bin".into(), sha256_bytes(b"\xff")),
    ]
}

fn netlist_sha() -> String {
    sha256_bytes(b"a structural netlist fingerprint stand-in")
}

// ── logical_design_id (pure core) ──────────────────────────────────────────────────────────

#[test]
fn design_id_is_leaf_order_independent() {
    let mut rev = leaves();
    rev.reverse();
    assert_eq!(
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a50tcpg236-1", None).unwrap(),
        logical_design_id_from(&netlist_sha(), &rev, "top", "xc7a50tcpg236-1", None).unwrap()
    );
}

#[test]
fn design_id_golden() {
    // Pinned hex: a change here means the id canonicalization changed, which re-keys every
    // existing vault entry — that must be a deliberate schema bump, never an accident.
    // (Pinned for the sv-elab schema; no vault data predates it.)
    assert_eq!(
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a50tcpg236-1", None).unwrap(),
        "fc8a561f654fcc94966baf4f843c1aee2ddff2ea420037018375fb2b3fe4819e"
    );
}

#[test]
fn design_id_changes_with_netlist_leaves_top_and_part() {
    let base =
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a50tcpg236-1", None).unwrap();
    let other_netlist = sha256_bytes(b"a different structure");
    assert_ne!(
        logical_design_id_from(&other_netlist, &leaves(), "top", "xc7a50tcpg236-1", None).unwrap(),
        base
    );
    let mut l = leaves();
    l[0].1 = sha256_bytes(b"new firmware");
    assert_ne!(
        logical_design_id_from(&netlist_sha(), &l, "top", "xc7a50tcpg236-1", None).unwrap(),
        base
    );
    assert_ne!(
        logical_design_id_from(
            &netlist_sha(),
            &leaves(),
            "other_top",
            "xc7a50tcpg236-1",
            None
        )
        .unwrap(),
        base
    );
    assert_ne!(
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a100tcsg324-1", None).unwrap(),
        base
    );
}

#[test]
fn design_id_tolerates_identical_duplicates_but_refuses_contradictions() {
    let mut l = leaves();
    l.push(l[0].clone()); // same path, same bytes: dedups
    assert_eq!(
        logical_design_id_from(&netlist_sha(), &l, "top", "p", None).unwrap(),
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "p", None).unwrap()
    );
    let mut l = leaves();
    l.push(("fw/prog.bin".into(), sha256_bytes(b"different"))); // same path, other bytes
    let err = logical_design_id_from(&netlist_sha(), &l, "top", "p", None).unwrap_err();
    assert!(err.contains("fw/prog.bin"), "error names the leaf: {err}");
}

#[test]
fn stubs_sha_is_key_material_and_absent_stays_absent() {
    // Some(stubs) re-keys; None matches the pre-stubs golden (absent != null, so
    // stub-free ids never rotate when the stub const evolves).
    let base = logical_design_id_from(&netlist_sha(), &leaves(), "top", "p", None).unwrap();
    let stubbed =
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "p", Some("aa")).unwrap();
    assert_ne!(base, stubbed);
    assert_ne!(
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "p", Some("bb")).unwrap(),
        stubbed,
        "a stub edit is a fingerprint-definition change"
    );
}

#[test]
fn compute_wrapper_propagates_svelab_hard_errors() {
    // no fallback by design: an svelab failure must surface as the vault's error verbatim,
    // never as a silently different id. (Trigger: cwd outside repo_root — the cheapest
    // hard error now that read_slang is built into the image's yosys and needs no plugin.)
    let env = SvelabEnv {
        image: svelab::SVELAB_IMAGE.into(),
        repo_root: "/definitely/not/a/prefix".into(),
        with_xilinx_stubs: false,
        in_image: false,
    };
    let m = DesignManifest {
        sources: vec!["a.sv".into()],
        data_leaves: leaves(),
        top: "top".into(),
        part: "xc7a50tcpg236-1".into(),
        plan: None,
    };
    let err = logical_design_id(&env, Path::new("/tmp"), &m).unwrap_err();
    assert!(err.contains("not under repo root"), "{err}");
}

// ── toolchain_runtime_config_id ────────────────────────────────────────────────────────────

fn opensstore_fields(nextpnr: &[u8]) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::json!({
        "nextpnr_mode": "host",
        "nextpnr_sha256": sha256_bytes(nextpnr),
        "image_id": "sha256:3c9e297bce30",
        "chipdb_sha256": sha256_bytes(b"chipdb"),
    }) {
        serde_json::Value::Object(m) => m,
        _ => unreachable!(),
    }
}

fn opensstore_config() -> ToolchainRuntimeConfig {
    ToolchainRuntimeConfig::Adapter {
        toolchain: "opensstore".into(),
        fields: opensstore_fields(b"nextpnr"),
    }
}

#[test]
fn toolchain_ids_are_distinct_across_toolchains_and_content() {
    let oss = toolchain_runtime_config_id(&opensstore_config());
    let viv = toolchain_runtime_config_id(&ToolchainRuntimeConfig::Vivado {
        version: "2025.2".into(),
    });
    let xc7 = toolchain_runtime_config_id(&ToolchainRuntimeConfig::Openxc7 {
        version: "2025.2".into(),
        chipdb_sha256: None,
    });
    // vivado 2025.2 and openxc7 2025.2 share a version STRING but never an identity.
    assert_ne!(viv, xc7);
    assert_ne!(oss, viv);

    let c = ToolchainRuntimeConfig::Adapter {
        toolchain: "opensstore".into(),
        fields: opensstore_fields(b"rebuilt nextpnr"),
    };
    assert_ne!(
        toolchain_runtime_config_id(&c),
        oss,
        "a fork rebuild re-keys"
    );
}

// ── build_id ───────────────────────────────────────────────────────────────────────────────

#[test]
fn build_id_separates_option_points_and_toolchains() {
    let d =
        logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a50tcpg236-1", None).unwrap();
    let t = toolchain_runtime_config_id(&opensstore_config());
    let mk = |pairs: &[(&str, &str)]| {
        build_id(
            &d,
            &t,
            &serde_json::Value::Object(
                pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect(),
            ),
        )
    };
    let mono = mk(&[("mode", "monolithic")]);
    let gens = mk(&[("mode", "gens-only")]);
    let bind = mk(&[("mode", "bind-only"), ("bind_style", "placement-only")]);
    let bind_rr = mk(&[("mode", "bind-only"), ("bind_style", "routing-reuse")]);
    let ids = [&mono, &gens, &bind, &bind_rr];
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            assert_ne!(a, b);
        }
    }
    // same design + options under vivado is a different build
    let viv = toolchain_runtime_config_id(&ToolchainRuntimeConfig::Vivado {
        version: "2025.2".into(),
    });
    assert_ne!(build_id(&d, &viv, &serde_json::json!({})), mono);
    // and the id is deterministic
    assert_eq!(mk(&[("mode", "monolithic")]), mono);
}

/// The build address must not move when an identity's shape moves from a typed enum to
/// adapter fields: these were computed by the launcher before the contract split.
#[test]
fn identity_hashes_match_the_pre_split_launcher() {
    let d = logical_design_id_from(&netlist_sha(), &leaves(), "top", "xc7a50tcpg236-1", None).unwrap();
    assert_eq!(d, "fc8a561f654fcc94966baf4f843c1aee2ddff2ea420037018375fb2b3fe4819e");
    let t = toolchain_runtime_config_id(&opensstore_config());
    assert_eq!(t, "2d6948c1ff8529c35da76365a96d875883c242a32062828e9e5dc50f04611757");
    let o = serde_json::json!({"mode": "bind-only", "bind_style": "fuzzy-routing", "num_hops": "2",
        "breakaway": "0.5", "floorplan": "abc", "knob.freq": "48"});
    assert_eq!(
        build_id(&d, &t, &o),
        "0fe03b6524b981fb2cd393bc10c77d6524e802628a381bf508a0a79949a1f7ee"
    );
}

/// A chipdb package joins openxc7's identity; a base-image device keeps the old bytes.
#[test]
fn openxc7_chipdb_packages_key_and_base_devices_do_not_move() {
    let base = |c: Option<&str>| {
        toolchain_runtime_config_id(&ToolchainRuntimeConfig::Openxc7 {
            version: "sha256:img".into(),
            chipdb_sha256: c.map(String::from),
        })
    };
    let old = canonical_hash(&serde_json::json!({
        "schema": 1, "kind": "toolchain_runtime_config",
        "config": {"toolchain": "openxc7", "version": "sha256:img"},
    }));
    assert_eq!(base(None), old);
    assert_ne!(base(Some("a")), old);
    assert_ne!(base(Some("a")), base(Some("b")));
}
