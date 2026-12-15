#[cfg(test)]
mod cases {
    use crate::testutil::{have, scratch};
    use crate::toolchain_stubs::Toolchains;
    use crate::{ShortshiftHome, Toolchain};
    use std::fs;
    use std::path::Path;

    fn fake_toolchain(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("toolchain.toml"),
            format!("name = \"{name}\"\nversion = \"0.2.0\"\n"),
        )
        .unwrap();
    }

    #[test]
    fn manifest_round_trips() {
        let dir = scratch("manifest");
        fake_toolchain(&dir, "opensstore");
        let tc = Toolchain::load(&dir).unwrap();
        assert_eq!(tc.name, crate::toolchain_stubs::Toolchains::Opensstore);
        assert_eq!(tc.version, "0.2.0");
        assert!(tc.source.is_none());
    }

    /// `[entry] build` and `flavor` are parsed only to be REFUSED: nothing honors them, and
    /// a key we would not obey must not parse quietly.
    #[test]
    fn unwired_manifest_keys_are_refused_not_ignored() {
        for (key, want) in [
            (
                "[entry]\nbuild = \"bin/entry\"\n",
                "[entry] build is not wired up",
            ),
            ("flavor = \"bin\"\n", "`flavor` is not wired up"),
        ] {
            let dir = scratch("unwired");
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("toolchain.toml"),
                format!("name = \"opensstore\"\nversion = \"0.2.0\"\n{key}"),
            )
            .unwrap();
            let err = Toolchain::load(&dir).unwrap_err();
            assert!(err.contains(want), "{err}");
        }
    }

    #[test]
    fn list_default_resolve_round_trip() {
        let home = ShortshiftHome {
            root: scratch("home"),
        };

        assert!(home.installed().is_empty());
        assert_eq!(home.get_default(), Ok(None));

        // a toolchain is just `modules/<name>` carrying a manifest — in the real home
        // that dir is tracked in the clone or filled by a submodule init.
        fake_toolchain(&home.toolchains_dir().join("vivado"), "vivado");
        // its manifest alone is not an install (every home has it): `install vivado` marks it
        fs::create_dir_all(home.vivado_marker().parent().unwrap()).unwrap();
        fs::write(home.vivado_marker(), "").unwrap();
        assert_eq!(home.installed(), vec![Toolchains::Vivado]);
        assert!(home.reject_if_installed(Toolchains::Vivado).is_err());
        assert!(home.reject_if_installed(Toolchains::Opensstore).is_ok());

        // no recorded default: openxc7, which is not installed here, so the error names it
        assert!(home.resolve(None).unwrap_err().contains("openxc7"));

        home.set_default(Toolchains::Vivado).unwrap();
        assert_eq!(home.get_default(), Ok(Some(Toolchains::Vivado)));
        let (name, dir) = home.resolve(None).unwrap();
        assert_eq!(name, Toolchains::Vivado);
        assert!(dir.join("toolchain.toml").is_file());

        // a KNOWN-but-not-installed toolchain is rejected (an unknown *name* can no longer
        // reach here — it fails to parse at the CLI/file boundary before resolve is called).
        assert!(home.resolve(Some(Toolchains::Openxc7)).is_err());
        assert!(home.set_default(Toolchains::Openxc7).is_err());
    }

    /// A stand-in for the shortshift repo: a toolchain tracked at `modules/vivado`.
    fn fake_origin(tag: &str) -> std::path::PathBuf {
        let origin = scratch(tag);
        fake_toolchain(&origin.join("modules/vivado"), "vivado");
        crate::testutil::git(&["init", "-q", "-b", "trunk"], &origin);
        crate::testutil::git(&["add", "-A"], &origin);
        crate::testutil::git(
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "x",
            ],
            &origin,
        );
        origin
    }

    #[test]
    fn bootstrap_clones_the_repo_into_a_non_empty_root() {
        if !have("git") {
            return;
        }
        let origin = fake_origin("origin-repo");
        let home = ShortshiftHome {
            root: scratch("home-bootstrap"),
        };
        // the root already holds manager state — `git clone` would refuse this dir
        fs::create_dir_all(&home.root).unwrap();
        fs::write(home.default_file(), "vivado\n").unwrap();

        home.ensure_repo_from(origin.to_str().unwrap(), Some("trunk"))
            .unwrap();

        // the home IS the checkout, so the repo's own toolchains are installed for free
        assert!(home.root.join(".git").exists());
        assert_eq!(home.installed(), vec![Toolchains::Vivado]);
        // and the untracked manager state survived the checkout
        assert_eq!(home.get_default(), Ok(Some(Toolchains::Vivado)));
    }

    #[test]
    fn bootstrap_leaves_an_existing_checkout_alone() {
        if !have("git") {
            return;
        }
        let origin = fake_origin("origin-repo-2");
        // SHORTSHIFT_HOME pointed at a dev's own checkout: never re-pointed at origin
        let home = ShortshiftHome { root: origin };
        home.ensure_repo_from("git@example.com:nope.git", None)
            .unwrap();
        assert_eq!(home.installed(), vec![Toolchains::Vivado]);
    }

    #[test]
    fn bootstrap_retries_after_failed_fetch() {
        let root = scratch("retry-fetch");
        let origin = root.join("origin");
        let home = ShortshiftHome {
            root: root.join("home"),
        };
        assert!(
            home.ensure_repo_from(origin.to_str().unwrap(), None)
                .is_err()
        );
        assert!(home.root.join(".git").exists());
        let fixture = fake_origin("retry-origin");
        fs::rename(fixture, &origin).unwrap();
        home.ensure_repo_from(origin.to_str().unwrap(), None)
            .unwrap();
        assert_eq!(home.installed(), vec![Toolchains::Vivado]);
        assert!(
            !home.state_root().join("manager/bootstrap.json").exists()
        );
    }

    #[test]
    fn bootstrap_preserves_colliding_files_and_can_resume() {
        let origin = fake_origin("collision-origin");
        let home = ShortshiftHome {
            root: scratch("collision-home"),
        };
        let collision = home.root.join("modules/vivado/toolchain.toml");
        fs::create_dir_all(collision.parent().unwrap()).unwrap();
        fs::write(&collision, "user content").unwrap();
        assert!(
            home.ensure_repo_from(origin.to_str().unwrap(), None)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&collision).unwrap(), "user content");
        fs::rename(&collision, home.root.join("saved-user-content")).unwrap();
        home.ensure_repo_from(origin.to_str().unwrap(), None)
            .unwrap();
        assert_eq!(home.installed(), vec![Toolchains::Vivado]);
    }

    #[test]
    fn a_fresh_home_unpacks_the_embedded_files_without_git() {
        let home = ShortshiftHome { root: scratch("share-home") };
        home.ensure_home().unwrap();
        for f in [
            "modules/images.toml",
            "modules/openxc7/openxc7.mk",
            "modules/openxc7/toolchain.toml",
            "modules/vivado/vivado.mk",
            "modules/sta/run_sta.sh",
            "crates/svelab/src/lib.rs",
            "crates/shortshift-contract/Cargo.toml",
            "modules/sta/sta_fidelity.sh",
            "modules/sta/Dockerfile.oracle-data",
            "modules/sta/oracle_data.sha256",
            "modules/sta/sta_fidelity_verdict.py",
            "modules/sta/write_bitstream_from_dcp.tcl",
            "examples/rca/shortshift.toml",
        ] {
            assert!(home.root.join(f).is_file(), "{f} not unpacked");
        }
        assert!(!home.root.join(".git").exists());
        // the stamp makes a second call a no-op, and a user edit survives it
        fs::write(home.root.join("modules/images.toml"), "edited").unwrap();
        home.ensure_home().unwrap();
        assert_eq!(fs::read_to_string(home.root.join("modules/images.toml")).unwrap(), "edited");
        // examples copy out
        let dest = scratch("share-examples");
        let first = ShortshiftHome::copy_examples(&dest).unwrap();
        assert!(first.copied > 10 && first.already == 0);
        assert!(dest.join("rca/shortshift.toml").is_file());
        // each example is its own repository with one commit and a .gitignore (git on the
        // test machine; without it the copy still works)
        if std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()) {
            assert_eq!(first.repos, 3);
            assert!(dest.join("rca/.git").is_dir());
            assert_eq!(fs::read_to_string(dest.join("rca/.gitignore")).unwrap(), crate::EXAMPLE_GITIGNORE);
            let st = std::process::Command::new("git").args(["status", "--porcelain"]).current_dir(dest.join("rca")).output().unwrap();
            assert!(st.stdout.is_empty(), "clean after the first commit: {}", String::from_utf8_lossy(&st.stdout));
        }
        // Setup supplies user-wide editor settings and tasks; examples carry project files.
        assert!(crate::share::SHARE.iter().all(|(rel, _, _)| !rel.split('/').any(|part| part == ".vscode")));
        for entry in fs::read_dir(&dest).unwrap() {
            let project = entry.unwrap().path();
            if project.is_dir() {
                assert!(!project.join(".vscode").exists(), "{}", project.display());
            }
        }
        // a second run (setup already copied them) succeeds and copies nothing
        let again = ShortshiftHome::copy_examples(&dest).unwrap();
        assert_eq!((again.copied, again.already, again.repos), (0, first.copied, 0));
        assert!(again.summary(&dest).contains("already"));
        // a missing file is put back; the others count as already there
        fs::remove_file(dest.join("rca/tb_rca.v")).unwrap();
        let back = ShortshiftHome::copy_examples(&dest).unwrap();
        assert_eq!((back.copied, back.already), (1, first.copied - 1));
        // a file the user changed is never overwritten, and nothing else is copied
        fs::write(dest.join("rca/rca.v"), "my edit").unwrap();
        fs::remove_file(dest.join("rca/tb_rca.v")).unwrap();
        let err = ShortshiftHome::copy_examples(&dest).unwrap_err();
        assert!(err.contains("rca.v") && err.contains("differs"), "{err}");
        assert_eq!(fs::read_to_string(dest.join("rca/rca.v")).unwrap(), "my edit");
        assert!(!dest.join("rca/tb_rca.v").exists());
    }

    #[test]
    fn a_folder_with_other_files_is_refused_and_nothing_is_moved() {
        // SHORTSHIFT_HOME=$HOME, with the real home at ~/.shortshift
        let root = scratch("foreign-home");
        fs::create_dir_all(root.join("Documents")).unwrap();
        fs::create_dir_all(root.join(".shortshift/chipdb")).unwrap();
        fs::write(root.join(".shortshift/chipdb/x.bin"), "db").unwrap();
        let home = ShortshiftHome { root: root.clone() };
        let err = home.ensure_home().unwrap_err();
        assert!(err.contains("not a shortshift home") && err.contains("Documents"), "{err}");
        assert!(root.join(".shortshift/chipdb/x.bin").is_file(), "the nested folder must not move");
        assert!(!root.join("chipdb").exists() && !root.join("modules").exists() && !root.join("manager").exists());
        // the same with the real home's stamp in it: still not an old nested home
        fs::create_dir_all(root.join(".shortshift/manager")).unwrap();
        fs::write(root.join(".shortshift/manager/share.stamp"), "stamp").unwrap();
        let err = home.ensure_home().unwrap_err();
        assert!(err.contains("not a shortshift home"), "{err}");
        assert!(root.join(".shortshift/chipdb/x.bin").is_file() && !root.join("manager").exists());
        // only the launcher's own names in a fresh folder are fine (setup's image cache)
        let fresh = scratch("cache-only-home");
        fs::create_dir_all(fresh.join("image-cache")).unwrap();
        ShortshiftHome { root: fresh.clone() }.ensure_home().unwrap();
        assert!(fresh.join("manager/share.stamp").is_file());
    }

    #[test]
    fn vivado_lists_only_once_installed_or_findable() {
        assert!(!crate::vivado_usable(false, false, false), "a fresh installed home");
        assert!(crate::vivado_usable(false, true, false), "after `install vivado`");
        assert!(crate::vivado_usable(false, false, true), "VIVADO_BIN or vivado on PATH");
        assert!(crate::vivado_usable(true, false, false), "a developer checkout");
    }

    #[test]
    fn a_missing_toolchain_error_names_the_install_command() {
        let home = ShortshiftHome { root: scratch("no-toolchain") };
        let err = home.resolve(Some(Toolchains::Opensstore)).unwrap_err();
        assert!(err.contains("shortshift install opensstore"), "{err}");
    }

    #[test]
    fn a_checkout_home_is_left_alone() {
        let home = ShortshiftHome { root: scratch("share-checkout") };
        fs::create_dir_all(home.root.join(".git")).unwrap();
        home.ensure_home().unwrap();
        assert!(!home.root.join("modules/images.toml").exists());
    }

    #[test]
    fn an_installed_home_keeps_state_at_its_top_and_moves_the_old_nested_state_up() {
        let root = scratch("state-migrate");
        fs::create_dir_all(root.join(".shortshift/chipdb")).unwrap();
        fs::create_dir_all(root.join(".shortshift/manager")).unwrap();
        fs::write(root.join(".shortshift/manager/share.stamp"), "old").unwrap();
        fs::write(root.join(".shortshift/chipdb/x.bin"), "db").unwrap();
        let home = ShortshiftHome { root: root.clone() };
        assert_eq!(home.state_root(), root);
        home.ensure_home().unwrap();
        assert_eq!(fs::read_to_string(root.join("chipdb/x.bin")).unwrap(), "db");
        assert!(!root.join(".shortshift").exists());
        assert!(root.join("manager/share.stamp").is_file());
    }
}
