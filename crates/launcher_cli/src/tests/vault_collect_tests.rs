//! collect_tests — the pure parts of the collector. The design manifest now comes from
//! shortshift.toml [design] (design_decl has its own strict tests); here we pin the
//! manifest MAPPING (xdc → data leaf) and the option-point range.

use super::*;

#[test]
fn manifest_maps_declaration_to_vault_shapes() {
    let dir = std::env::temp_dir().join(format!("vault-collect-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("shortshift.toml"),
        "[design]\ntop = \"bram_gen_test_top\"\nsources = [\"a.v\", \"b.v\"]\nxdc = \"basys3.xdc\"\n",
    )
    .unwrap();
    let m = design_manifest(&dir, &std::collections::BTreeMap::new()).unwrap();
    assert_eq!(m.top, "bram_gen_test_top");
    assert_eq!(m.sources, vec!["a.v", "b.v"]);
    assert_eq!(m.data_leaves.len(), 1);
    assert_eq!(m.data_leaves[0].0, "basys3.xdc");
    assert_eq!(m.part, "xc7a50tcpg236-1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_declaration_is_a_hard_error_no_makefile_fallback() {
    let dir = std::env::temp_dir().join(format!("vault-collect-nodecl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Makefile"), "TOP := t\nDESIGN_SOURCES := a.v\n").unwrap();
    let err = design_manifest(&dir, &std::collections::BTreeMap::new()).unwrap_err();
    assert!(
        err.contains("shortshift.toml"),
        "no scraping fallback: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

