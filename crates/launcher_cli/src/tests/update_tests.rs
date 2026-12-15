use super::*;
use crate::image_tarball::Tarball;

const A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const A2: &str = "sha256:a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2";
const B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const B2: &str = "sha256:b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";

fn tarball(file: &str, sha: char, id: &str, manifest: &str) -> Tarball {
    Tarball {
        file: file.into(),
        sha256: sha.to_string().repeat(64),
        image_id: id.into(),
        manifest: manifest.into(),
        layers_from: None,
        size: None,
    }
}

fn pin(reference: &str, tarballs: &[(&str, Tarball)], digest: &str) -> ImagePin {
    ImagePin {
        reference: reference.into(),
        digest: digest.into(),
        context: "ctx".into(),
        dockerfile: None,
        build_args: BTreeMap::new(),
        arg_images: BTreeMap::new(),
        tarball: tarballs.iter().map(|(a, t)| (a.to_string(), t.clone())).collect(),
    }
}

fn rec(reference: &str, id: &str, how: InstallHow, digest: &str) -> InstalledImage {
    InstalledImage { reference: reference.into(), digest: digest.into(), image_id: id.into(), how }
}

fn tc(name: Toolchains, key: &str, r: InstalledImage) -> Item {
    Item { what: What::Toolchain(name), key: key.into(), state: State::Image(r) }
}

fn one(items: &[Item], pins: &BTreeMap<String, ImagePin>) -> Action {
    let steps = plan(items, pins, "amd64");
    assert_eq!(steps.len(), 1);
    steps[0].action.clone()
}

fn pins(entries: &[(&str, ImagePin)]) -> BTreeMap<String, ImagePin> {
    entries.iter().map(|(k, p)| (k.to_string(), p.clone())).collect()
}

#[test]
fn a_tarball_install_matching_either_id_is_kept() {
    let p = pins(&[("openxc7", pin("r/oxc:b4", &[("amd64", tarball("o.tar.zst", 'c', A, A2))], ""))]);
    for id in [A, A2] {
        let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b4", id, InstallHow::Tarball, ""));
        assert_eq!(one(&[it], &p), Action::Keep);
    }
}

#[test]
fn a_moved_tarball_pin_reinstalls_and_drops_the_old_image() {
    let p = pins(&[("openxc7", pin("r/oxc:b4", &[("amd64", tarball("o.tar.zst", 'c', B, B2))], ""))]);
    let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b3", A, InstallHow::Tarball, ""));
    assert_eq!(one(&[it], &p), Action::Reinstall { old_image: Some(A.into()), reason: Reason::Moved });
}

#[test]
fn rollback_is_the_same_comparison_in_the_other_direction() {
    // installed b4, the older launcher pins b3: reinstall b3
    let p = pins(&[("openxc7", pin("r/oxc:b3", &[("amd64", tarball("o3.tar.zst", 'd', A, A2))], ""))]);
    let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b4", B, InstallHow::Tarball, ""));
    assert_eq!(one(&[it], &p), Action::Reinstall { old_image: Some(B.into()), reason: Reason::Moved });
}

#[test]
fn only_this_architectures_tarball_counts() {
    let p = pins(&[("openxc7", pin("r/oxc:b4", &[("arm64", tarball("o.tar.zst", 'c', A, A2))], ""))]);
    let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b3", B, InstallHow::Tarball, ""));
    // nothing published for amd64: say how to rebuild, change nothing
    assert!(matches!(one(&[it], &p), Action::Manual(m) if m.contains("--build-image") && m.contains("amd64")));
}

#[test]
fn pulls_compare_digests() {
    let p = pins(&[("sta", pin("r/sta:2", &[], B))]);
    let same = Item { what: What::Addon("sta".into()), key: "sta".into(), state: State::Image(rec("r/sta:2", A, InstallHow::Pull, B)) };
    assert_eq!(one(&[same.clone()], &p), Action::Keep);
    let moved = pins(&[("sta", pin("r/sta:3", &[], B2))]);
    assert_eq!(one(&[same], &moved), Action::Reinstall { old_image: Some(A.into()), reason: Reason::Moved });
}

#[test]
fn a_pull_install_moves_to_a_published_tarball() {
    let p = pins(&[("sta", pin("r/sta:2", &[("amd64", tarball("s.tar.zst", 'e', B, B2))], A2))]);
    let it = Item { what: What::Addon("sta".into()), key: "sta".into(), state: State::Image(rec("r/sta:2", A, InstallHow::Pull, A2)) };
    assert!(matches!(one(&[it], &p), Action::Reinstall { .. }));
}

#[test]
fn local_builds_of_the_same_ref_are_kept() {
    let p = pins(&[("openxc7", pin("r/oxc:b4", &[("amd64", tarball("o.tar.zst", 'c', B, B2))], ""))]);
    let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b4", A, InstallHow::Build, ""));
    assert_eq!(one(&[it], &p), Action::Keep);
}

#[test]
fn local_builds_of_a_moved_ref_use_the_published_image_or_say_how_to_rebuild() {
    let it = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b3", A, InstallHow::Build, ""));
    let published = pins(&[("openxc7", pin("r/oxc:b4", &[("amd64", tarball("o.tar.zst", 'c', B, B2))], ""))]);
    assert!(matches!(one(&[it.clone()], &published), Action::Reinstall { .. }));
    let unpublished = pins(&[("openxc7", pin("r/oxc:b4", &[], ""))]);
    assert!(matches!(one(&[it], &unpublished), Action::Manual(m) if m.contains("shortshift install openxc7 --build-image")));
}

#[test]
fn opensstore_is_compared_against_its_engines_pin() {
    let p = pins(&[
        ("opensstore", pin("r/os:0.1.0", &[], "")),
        ("opensstore-himbaechel", pin("r/os:hb-b4", &[("amd64", tarball("os.tar.zst", 'f', B, B2))], "")),
    ]);
    let it = tc(Toolchains::Opensstore, "opensstore-himbaechel", rec("r/os:hb-b4", B2, InstallHow::Tarball, ""));
    assert_eq!(one(&[it], &p), Action::Keep);
}

#[test]
fn source_installs_and_dropped_pins_are_left_to_a_person() {
    let src = Item { what: What::Toolchain(Toolchains::Opensstore), key: "opensstore".into(), state: State::Source };
    assert!(matches!(one(&[src.clone()], &BTreeMap::new()), Action::Manual(_)));
    let gone = tc(Toolchains::Openxc7, "openxc7", rec("r/oxc:b4", A, InstallHow::Tarball, ""));
    assert!(matches!(one(&[gone.clone()], &BTreeMap::new()), Action::Manual(m) if m.contains("[openxc7]")));
    // doctor flags the dropped pin, not the source install
    let steps = plan(&[src, gone], &BTreeMap::new(), "amd64");
    let b = behind(&steps);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].item.key, "openxc7");
}

fn chip(stem: &str, from: Option<&str>) -> Item {
    let p = Package { name: format!("chipdb-{stem}"), family: Family::Himbaechel, stem: stem.into(), prepackaged: true };
    Item {
        what: What::Chipdb(p),
        key: format!("chipdb-{}-{stem}", chipdb::HIMBAECHEL_FAMILY),
        state: State::Package { from: from.map(str::to_string) },
    }
}

#[test]
fn chip_databases_compare_the_recorded_tarball_sha() {
    let key = format!("chipdb-{}-xc7a50t", chipdb::HIMBAECHEL_FAMILY);
    let p = pins(&[(&key, pin("r/chipdb:50t", &[("amd64", tarball("c.tar.zst", 'c', A, A2))], ""))]);
    let sha = "c".repeat(64);
    assert_eq!(one(&[chip("xc7a50t", Some(&sha))], &p), Action::Keep);
    assert_eq!(
        one(&[chip("xc7a50t", Some(&"d".repeat(64)))], &p),
        Action::Reinstall { old_image: None, reason: Reason::Moved }
    );
    // installed before records existed: fetched once more, and doctor does not nag about it
    let steps = plan(&[chip("xc7a50t", None)], &p, "amd64");
    assert_eq!(steps[0].action, Action::Reinstall { old_image: None, reason: Reason::Unrecorded });
    assert!(behind(&steps).is_empty());
}

#[test]
fn locally_built_chip_databases_without_a_published_package_are_kept() {
    let key = format!("chipdb-{}-xc7k480t", chipdb::HIMBAECHEL_FAMILY);
    let p = pins(&[(&key, pin("r/chipdb:480t", &[], ""))]);
    assert_eq!(one(&[chip("xc7k480t", None)], &p), Action::Keep);
}

#[test]
fn an_old_chipdb_family_is_replaced_by_the_current_ones_published_dies() {
    let key = format!("chipdb-{}-xc7a50t", chipdb::HIMBAECHEL_FAMILY);
    let p = pins(&[(&key, pin("r/chipdb:50t", &[("amd64", tarball("c.tar.zst", 'c', A, A2))], ""))]);
    let old = Item {
        what: What::OldChipdbFamily { dir: "hb-old-db1".into(), dies: vec!["xc7a50t".into(), "xc7a100t".into()] },
        key: String::new(),
        state: State::Orphan,
    };
    match one(&[old], &p) {
        Action::Replace { install } => {
            assert_eq!(install.iter().map(|p| p.stem.as_str()).collect::<Vec<_>>(), ["xc7a50t"]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn superseded_refs_are_the_old_pins_the_new_ones_drop() {
    let old = "[base]\nref = \"r/base:3\"\ncontext = \"x\"\n[openxc7]\nref = \"r/oxc:b3\"\ncontext = \"y\"\n[sta]\nref = \"r/sta:1\"\ncontext = \"z\"\n";
    let new = "[base]\nref = \"r/base:4\"\ncontext = \"x\"\n[openxc7]\nref = \"r/oxc:b4\"\ncontext = \"y\"\nfuture_field = 1\n[sta]\nref = \"r/sta:1\"\ncontext = \"z\"\n";
    assert_eq!(superseded_refs(old, new), ["r/base:3", "r/oxc:b3"]);
    assert!(superseded_refs(new, new).is_empty());
    assert!(superseded_refs("not toml [", new).is_empty());
}

#[test]
fn shipped_pins_have_refs() {
    let refs = pin_refs(include_str!("../../../../modules/images.toml"));
    assert!(refs.iter().any(|r| r.contains("shortshift-base")));
}

#[test]
fn stale_cache_files_are_those_no_pin_names() {
    let p = pins(&[
        ("base", pin("r/base:4", &[("amd64", tarball("base-4.tar.zst", 'a', A, A2)), ("arm64", tarball("base-4-arm.tar.zst", 'b', B, B2))], "")),
    ]);
    let files: Vec<String> =
        ["base-4.tar.zst", "base-4-arm.tar.zst", "base-3.tar.zst", "base-3.tar.zst.part", "notes.txt"].iter().map(|s| s.to_string()).collect();
    assert_eq!(stale_cache_files(&files, &p), ["base-3.tar.zst", "base-3.tar.zst.part"]);
}

#[test]
fn only_a_shortshift_launcher_checkout_counts_as_a_developer_home() {
    let ours = [
        "origin\thttps://github.com/dsandall/shortshift_launcher.git (fetch)\n",
        "origin\tgit@github.com:dsandall/shortshift_launcher.git (push)\n",
        "fork\thttps://example.org/me/shortshift_launcher/ (fetch)\n",
    ];
    for r in ours {
        assert!(is_shortshift_remote(r), "{r}");
    }
    for r in [
        "origin\thttps://github.com/dsandall/shortshift.git (fetch)\n",
        "origin\tgit@github.com:dsandall/some-other-project.git (fetch)\n",
        "origin\thttps://github.com/x/not_shortshift_launcher.git (fetch)\n",
        "",
    ] {
        assert!(!is_shortshift_remote(r), "{r:?}");
    }
}

#[test]
fn a_foreign_checkout_home_is_refused_and_left_untouched() {
    let d = std::env::temp_dir().join(format!("ss-foreign-home-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "git@github.com:someone/my-thesis.git"]);
    fs::write(d.join("thesis.tex"), b"x").unwrap();
    let home = ShortshiftHome { root: d.clone() };
    let o = Options { check: false, version: None, yes: true, repin_only: false };
    let e = run(&home, &o).unwrap_err();
    assert!(e.contains("another project"), "{e}");
    let e = crate::uninstall::run(&home, true, true).unwrap_err();
    assert!(e.contains("another project"), "{e}");
    assert!(d.join("thesis.tex").is_file() && !d.join(".shortshift").exists());
    // this repository's checkout is a developer home
    git(&["remote", "set-url", "origin", "https://github.com/dsandall/shortshift_launcher.git"]);
    assert!(refuse_foreign_checkout(&home, "update").is_ok());
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn published_id_prefers_the_tarball() {
    let p = pin("r/x:1", &[("amd64", tarball("x.tar.zst", 'a', A, A2))], B);
    assert_eq!(published_id(&p, "amd64").unwrap(), "a".repeat(64));
    assert_eq!(published_id(&p, "arm64").unwrap(), B);
    assert_eq!(published_id(&pin("r/x:1", &[], ""), "amd64"), None);
}
