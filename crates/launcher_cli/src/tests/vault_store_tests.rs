//! store_tests — the on-disk layer's idempotent-or-error contract, hermetic (tempdir).

use super::*;
use serde_json::json;

fn tempdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("vault-store-test-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn identity_files_are_idempotent_but_refuse_divergence() {
    let d = tempdir("identity");
    let v = Vault::of(&d);
    let design = json!({"top": "t", "part": "p"});
    v.record_design("ldid1", &design).unwrap();
    v.record_design("ldid1", &design).unwrap(); // byte-identical rewrite: fine
    let err = v
        .record_design("ldid1", &json!({"top": "OTHER", "part": "p"}))
        .unwrap_err();
    assert!(
        err.contains("DIFFERENT content"),
        "divergent rewrite must refuse: {err}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn runtime_appends_never_overwrite() {
    let d = tempdir("runtime");
    let v = Vault::of(&d);
    let p1 = v
        .append_runtime("l", "b", 1234, &json!({"wall_s": 1}))
        .unwrap();
    let p2 = v
        .append_runtime("l", "b", 1234, &json!({"wall_s": 2}))
        .unwrap();
    assert_ne!(p1, p2, "same-ms measurements both survive");
    assert!(p1.exists() && p2.exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn list_walks_designs_and_builds() {
    let d = tempdir("list");
    let v = Vault::of(&d);
    v.record_build("l1", "b1", &json!({})).unwrap();
    v.record_build("l1", "b2", &json!({})).unwrap();
    v.record_build("l2", "b3", &json!({})).unwrap();
    assert_eq!(
        v.list(),
        vec![
            ("l1".to_string(), "b1".to_string()),
            ("l1".to_string(), "b2".to_string()),
            ("l2".to_string(), "b3".to_string()),
        ]
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn concurrent_identity_writers_cannot_both_publish_different_content() {
    let d = tempdir("concurrent-identity");
    let barrier = std::sync::Barrier::new(16);
    let accepted = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..16)
            .map(|i| {
                let (d, barrier) = (&d, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    Vault::of(d)
                        .record_design("l", &json!({"writer": i}))
                        .is_ok()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| usize::from(h.join().unwrap()))
            .sum::<usize>()
    });
    assert_eq!(accepted, 1, "only one divergent identity may be accepted");
    let stored = Vault::read_json(&Vault::of(&d).design_dir("l").join("design.json")).unwrap();
    assert!(stored["writer"].as_u64().unwrap() < 16);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn subprocess_writer() {
    let Some(root) = std::env::var_os("SHORTSHIFT_TEST_VAULT_WRITER") else {
        return;
    };
    let v = Vault::of(std::path::Path::new(&root));
    let pid = std::process::id();
    for i in 0..24 {
        let reading = json!({"writer": pid, "reading": i});
        v.append_runtime("l", "b", 1234, &reading).unwrap();
        v.record_oracle("l", "b", "key", &[reading]).unwrap();
    }
}

#[test]
fn processes_preserve_all_runtimes_and_oracle_observations() {
    let d = tempdir("process-writers");
    let mut children: Vec<_> = (0..8)
        .map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "vault::store::tests::subprocess_writer"])
                .env("SHORTSHIFT_TEST_VAULT_WRITER", &d)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let bdir = Vault::of(&d).build_dir("l", "b");
    let paths = Vault::runtime_paths(&bdir);
    assert_eq!(paths.len(), 8 * 24);
    assert_eq!(paths.last().unwrap().file_name().unwrap(), "1234-191.json");
    let history = Vault::read_json(&bdir.join("oracle/key.json")).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 8 * 24);
    let observations: std::collections::BTreeSet<_> = paths
        .iter()
        .map(|p| Vault::read_json(p).unwrap().to_string())
        .collect();
    assert_eq!(observations.len(), 8 * 24);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn readers_ignore_unpublished_files_and_order_same_ms_runs_numerically() {
    let d = tempdir("published-only");
    let v = Vault::of(&d);
    for i in 0..12 {
        v.append_runtime("l", "b", 1234, &json!({"run": i}))
            .unwrap();
    }
    let bdir = v.build_dir("l", "b");
    std::fs::write(bdir.join("runtime/.write-interrupted.tmp"), "partial json").unwrap();
    let paths = Vault::runtime_paths(&bdir);
    assert_eq!(paths.len(), 12);
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(Vault::read_json(path).unwrap()["run"], i);
    }
    let _ = std::fs::remove_dir_all(&d);
}
