//! vault_adapter_tests — the launcher's adapter client against a stand-in sstore (a shell
//! script in a source-checkout home), so no image or docker is needed.

use super::*;
use crate::testutil::scratch;

#[cfg(unix)]
fn home_with_sstore(tag: &str, script: &str) -> ShortshiftHome {
    use std::os::unix::fs::PermissionsExt;
    let home = ShortshiftHome { root: scratch(tag) };
    let bin = home.root.join("modules/opensstore/target/release/sstore");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    // Written next to it and copied in by `cp`, so this process never holds the script open
    // for writing: a fork by another test thread would inherit that descriptor until its
    // exec, and running the script then fails with "Text file busy" (ETXTBSY).
    let draft = bin.with_extension("draft");
    std::fs::write(&draft, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(std::process::Command::new("cp").arg("-p").arg(&draft).arg(&bin).status().unwrap().success());
    home
}

#[cfg(unix)]
#[test]
fn describe_reads_the_toolchains_points_and_knobs() {
    let home = home_with_sstore(
        "adapter-describe",
        r#"[ "$1 $2" = "vault describe" ] || exit 9
echo '{"schema":1,"toolchain":"t","knobs":[],"points":[{"label":"p","flow":"bind","stock":true}],"modes":["m"]}'"#,
    );
    let d = describe(&home).unwrap();
    assert_eq!(d.toolchain, "t");
    assert_eq!(d.point("p").unwrap().flow, "bind");
    assert_eq!(d.surface["modes"], serde_json::json!(["m"]));
}

#[cfg(unix)]
#[test]
fn a_newer_protocol_is_refused_by_name() {
    let home = home_with_sstore(
        "adapter-schema",
        r#"echo '{"schema":2,"toolchain":"t","knobs":[],"points":[]}'"#,
    );
    let err = describe(&home).unwrap_err();
    assert!(err.contains("schema 2") && err.contains("upgrade"), "{err}");
}

#[cfg(unix)]
#[test]
fn a_failing_or_garbled_toolchain_says_so() {
    let fails = home_with_sstore("adapter-fails", "echo 'no such point' >&2; exit 3");
    let err = describe(&fails).unwrap_err();
    assert!(err.contains("sstore vault describe failed") && err.contains("no such point"), "{err}");
    let garbled = home_with_sstore("adapter-garbled", "echo 'not json'");
    assert!(describe(&garbled).unwrap_err().contains("unexpected shape"));
}

#[test]
fn a_record_hashes_as_its_toolchain_and_fields() {
    let r: PointRecord = serde_json::from_value(serde_json::json!({
        "schema": 1, "toolchain": "opensstore",
        "runtime_config": {"image_id": "i", "chipdb_sha256": "c"}, "options": {}
    }))
    .unwrap();
    match runtime_config(&r) {
        ToolchainRuntimeConfig::Adapter { toolchain, fields } => {
            assert_eq!(toolchain, "opensstore");
            assert_eq!(fields["chipdb_sha256"], "c");
        }
        other => panic!("{other:?}"),
    }
}
