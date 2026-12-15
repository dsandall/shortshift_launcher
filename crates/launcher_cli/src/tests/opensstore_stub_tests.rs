//! toolchain_stubs/opensstore.rs tests (extracted per the src/tests/ convention).

use super::{NAME, install, source_build};
use crate::ShortshiftHome;
use crate::testutil::{git, have, scratch};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A home that already IS a checkout (the `SHORTSHIFT_HOME=<my checkout>` case), with
/// the toolchain tracked at `modules/opensstore` — so `install` skips the bootstrap
/// and the submodule init, and exercises build → validate → stamp.
fn home_with_source_toolchain(tag: &str, build_script: &str) -> (ShortshiftHome, PathBuf) {
    let home = ShortshiftHome { root: scratch(tag) };
    let dir = home.toolchains_dir().join(NAME.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("toolchain.toml"),
        "name = \"opensstore\"\nversion = \"0.0.0-dev\"\n\
         [source]\nbuild = \"build.sh\"\n",
    )
    .unwrap();
    let script = dir.join("build.sh");
    fs::write(&script, build_script).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    git(&["init", "-q"], &home.root);
    (home, dir)
}

const A_BUILD_THAT_SUCCEEDS: &str = "#!/bin/sh\nexit 0\n";
const A_BUILD_THAT_FAILS: &str = "#!/bin/sh\nexit 1\n";

#[test]
fn install_builds_the_toolchain_in_the_checkout_and_stamps_provenance() {
    if !have("git") {
        return;
    }
    let (home, dir) = home_with_source_toolchain("home-src", A_BUILD_THAT_SUCCEEDS);
    // present but unbuilt: the manifest is tracked, so only the marker can tell
    assert!(home.installed().is_empty());

    install(&home, None, false, true, None).unwrap();

    assert_eq!(home.installed(), vec![NAME]);
    let prov = fs::read_to_string(home.install_marker(NAME)).unwrap();
    assert!(prov.contains("flavor = \"src\""));
    assert!(prov.contains("commit = \""));
    // the marker lives in the manager's state, never in the toolchain's own tree
    assert!(!dir.join(".shortshift").exists());
    // asking again for the engine that is there succeeds without rebuilding (setup re-runs it)
    assert_eq!(
        install(&home, None, false, true, None).unwrap(),
        crate::opensstore_driver::Engine::Legacy
    );
    // asking for the other engine is refused: never swapped silently
    assert!(
        install(&home, None, false, false, Some(crate::opensstore_driver::Engine::Himbaechel))
            .unwrap_err()
            .contains("already installed")
    );
}

/// The install MARKER is the proof of a build: it is only written after the build script
/// succeeds. (A script that exits 0 while producing nothing is not caught here.)
#[test]
fn a_failing_build_leaves_the_toolchain_uninstalled() {
    if !have("git") {
        return;
    }
    // the tracked manifest survives a failed build, so the marker is what saves us
    let (home, _dir) = home_with_source_toolchain("home-src-bad", A_BUILD_THAT_FAILS);

    assert!(
        install(&home, None, false, true, None)
            .unwrap_err()
            .contains("in-repo build script")
    );

    // a half-built toolchain must not advertise itself as usable...
    assert!(home.installed().is_empty());
    assert!(!home.install_marker(NAME).exists());
    assert!(
        home.resolve(Some(NAME))
            .unwrap_err()
            .contains("not installed")
    );
    // ...and must stay retryable (its dir is tracked — it cannot be cleaned away)
    assert!(home.reject_if_installed(NAME).is_ok());
}

#[test]
fn source_build_rejects_a_toolchain_that_did_not_check_out() {
    let missing = scratch("home-src-empty");
    assert!(
        source_build(Path::new(&missing))
            .unwrap_err()
            .contains("submodule did not check out")
    );
}
