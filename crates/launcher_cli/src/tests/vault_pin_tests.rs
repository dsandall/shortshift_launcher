//! Unit tests for vault/pin.rs — the artifact pinning layer.

use super::*;
use serde_json::json;

fn td(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ss-vaultpin-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn write(p: &std::path::Path, bytes: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// A minimal store: one bind package (with gen_selection naming one obit), one failure
/// record, one gen obit.
fn seed_store(project: &std::path::Path, key: &str) {
    let store = project.join(".sstore");
    let pkg = store.join("actions/bind").join(key);
    let stats = json!({
        "bind_action_key": key,
        "gen_selection": {"partitions": {
            "gen0": {"spec_address": "spec-aaaa", "impl_id": "impl-bbbb"},
            "unresolved": {"spec_address": null, "impl_id": null},
        }},
    });
    write(&pkg.join("manifest.json"), b"{\"members\":{}}");
    write(
        &pkg.join("bind_stats.json"),
        &serde_json::to_vec(&stats).unwrap(),
    );
    write(&pkg.join("bind.bit"), b"bit-bytes");
    write(
        &store
            .join("actions/bind-failures")
            .join(key)
            .join("1000/manifest.json"),
        b"{\"members\":{}}",
    );
    write(
        &store
            .join("actions/bind-failures")
            .join(key)
            .join("1000/bind_route.out"),
        b"fail-diag",
    );
    let obit = store.join("spec-aaaa/impl-bbbb");
    write(&obit.join("manifest.json"), b"{\"members\":{}}");
    write(&obit.join("gen_state.json"), b"{\"cells\":{}}");
}

#[test]
fn pin_mirrors_store_layout_and_reports_relative_paths() {
    let root = td("mirror");
    let project = root.join("ex");
    let key = "k".repeat(64);
    seed_store(&project, &key);
    let art = project.join(".vault/ldid-1/artifacts");

    let out = pin_bind_artifacts(&project, &art, &key).unwrap();
    assert_eq!(
        out.package.as_deref(),
        Some(format!("actions/bind/{key}").as_str())
    );
    assert_eq!(
        out.failures,
        vec![format!("actions/bind-failures/{key}/1000")]
    );
    assert_eq!(out.gens_pinned, 1); // the null-address partition is skipped, not an error

    // the pinned slice mirrors the store byte-for-byte, at the row-recorded rel paths
    assert_eq!(
        std::fs::read(art.join(out.package.as_ref().unwrap()).join("bind.bit")).unwrap(),
        b"bit-bytes"
    );
    assert_eq!(
        std::fs::read(art.join(&out.failures[0]).join("bind_route.out")).unwrap(),
        b"fail-diag"
    );
    assert!(art.join("spec-aaaa/impl-bbbb/gen_state.json").is_file());

    // THE point of the pin: evidence survives a store wipe
    std::fs::remove_dir_all(project.join(".sstore")).unwrap();
    assert_eq!(
        std::fs::read(art.join(format!("actions/bind/{key}/bind.bit"))).unwrap(),
        b"bit-bytes"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pin_is_idempotent_and_appends_new_failures() {
    let root = td("idem");
    let project = root.join("ex");
    let key = "k".repeat(64);
    seed_store(&project, &key);
    let art = project.join(".vault/ldid-1/artifacts");

    pin_bind_artifacts(&project, &art, &key).unwrap();
    // second failed attempt lands in the store; re-pin picks it up, touching nothing else
    write(
        &project
            .join(".sstore/actions/bind-failures")
            .join(&key)
            .join("2000/manifest.json"),
        b"{\"members\":{}}",
    );
    let out2 = pin_bind_artifacts(&project, &art, &key).unwrap();
    assert_eq!(out2.failures.len(), 2);
    assert!(
        art.join(format!("actions/bind-failures/{key}/2000"))
            .is_dir()
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pin_with_nothing_in_the_store_is_a_loud_error() {
    let root = td("empty");
    let project = root.join("ex");
    std::fs::create_dir_all(project.join(".sstore")).unwrap();
    let err = pin_bind_artifacts(&project, &project.join("art"), &"k".repeat(64)).unwrap_err();
    assert!(err.contains("nothing to pin"), "{err}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn failure_only_pin_reads_gen_selection_from_the_pinned_failure_record() {
    let root = td("failonly");
    let project = root.join("ex");
    let key = "k".repeat(64);
    seed_store(&project, &key);
    // no success package this time
    std::fs::remove_dir_all(project.join(".sstore/actions/bind")).unwrap();
    // the failure record carries its own bind_stats naming the obit
    write(
        &project
            .join(".sstore/actions/bind-failures")
            .join(&key)
            .join("1000/bind_stats.json"),
        &serde_json::to_vec(&json!({
            "gen_selection": {"partitions": {
                "gen0": {"spec_address": "spec-aaaa", "impl_id": "impl-bbbb"}}}
        }))
        .unwrap(),
    );
    let art = project.join(".vault/ldid-1/artifacts");
    let out = pin_bind_artifacts(&project, &art, &key).unwrap();
    assert!(out.package.is_none());
    assert_eq!(out.failures.len(), 1);
    assert_eq!(out.gens_pinned, 1);
    assert!(art.join("spec-aaaa/impl-bbbb/gen_state.json").is_file());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_evidence_pins_present_files_and_skips_absent_ones() {
    let root = td("evidence");
    let project = root.join("ex");
    write(
        &project.join("build/vivado/util.rpt"),
        b"| Slice LUTs | 5 |",
    );
    let art = project.join(".vault/ldid-1/artifacts");
    let want = vec![
        "build/vivado/util.rpt".to_string(),
        "build/opensstore/top_routed.json".to_string(), // never produced
    ];
    let pinned = pin_build_evidence(&project, &art, "bid-1/1000", &want).unwrap();
    assert_eq!(pinned, vec!["evidence/bid-1/1000/util.rpt".to_string()]);
    assert_eq!(
        std::fs::read(art.join("evidence/bid-1/1000/util.rpt")).unwrap(),
        b"| Slice LUTs | 5 |"
    );
    // idempotent: a second pin of the same slot leaves the file and the list alone
    let again = pin_build_evidence(&project, &art, "bid-1/1000", &want).unwrap();
    assert_eq!(again, pinned);
    // nothing present → nothing pinned, no error
    assert!(
        pin_build_evidence(&project, &art, "bid-2/2000", &want[1..])
            .unwrap()
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&root);
}
