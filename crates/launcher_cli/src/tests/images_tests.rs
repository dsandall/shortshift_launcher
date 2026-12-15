use super::*;
use std::collections::BTreeMap;

fn pin(digest: &str, context: &str) -> ImagePin {
    ImagePin {
        reference: "ghcr.io/x/tc:1".into(),
        digest: digest.into(),
        context: context.into(),
        dockerfile: None,
        build_args: BTreeMap::new(),
        arg_images: BTreeMap::new(),
        tarball: BTreeMap::new(),
    }
}

#[test]
fn shipped_pins_parse_and_cover_the_image_toolchains() {
    let text = include_str!("../../../../modules/images.toml");
    let pins = parse_pins(text).unwrap();
    for name in ["openxc7", "opensstore", "sta"] {
        assert!(pins.contains_key(name), "{name} pin missing");
    }
}

#[test]
fn unknown_pin_keys_are_rejected() {
    assert!(parse_pins("[openxc7]\nref = \"a\"\ncontext = \"b\"\ntag = \"c\"\n").is_err());
}

#[test]
fn pull_uses_ref_at_digest() {
    let d = "sha256:".to_string() + &"a".repeat(64);
    let p = plan(&pin(&d, "modules/x"), false, Path::new("/h"), "amd64").unwrap();
    assert_eq!(p, Plan::Pull(format!("ghcr.io/x/tc:1@{d}")));
}

#[test]
fn unpublished_pin_points_at_build_image() {
    let err = plan(&pin("", "modules/x"), false, Path::new("/h"), "amd64").unwrap_err();
    assert!(err.contains("--build-image"), "{err}");
}

#[test]
fn malformed_digest_is_rejected() {
    assert!(plan(&pin("abc", "modules/x"), false, Path::new("/h"), "amd64").is_err());
}

#[test]
fn build_resolves_local_context_under_home_and_keeps_urls() {
    let p = plan(&pin("", "modules/x"), true, Path::new("/h"), "amd64").unwrap();
    assert_eq!(
        p,
        Plan::Build { context: "/h/modules/x".into(), tag: "ghcr.io/x/tc:1".into(), dockerfile: None, build_args: BTreeMap::new(), arg_images: BTreeMap::new() }
    );
    let url = "https://example.com/r.git#trunk";
    let p = plan(&pin("", url), true, Path::new("/h"), "amd64").unwrap();
    assert_eq!(p, Plan::Build { context: url.into(), tag: "ghcr.io/x/tc:1".into(), dockerfile: None, build_args: BTreeMap::new(), arg_images: BTreeMap::new() });
}

#[test]
fn arg_images_resolve_under_home() {
    let mut p = pin("", "modules/x");
    p.arg_images.insert("SHORTSHIFT_CRATES".into(), "crates".into());
    match plan(&p, true, Path::new("/h"), "amd64").unwrap() {
        Plan::Build { arg_images, .. } => assert_eq!(arg_images["SHORTSHIFT_CRATES"], "/h/crates"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn marker_round_trips() {
    let rec = InstalledImage {
        reference: "r".into(),
        digest: String::new(),
        image_id: "sha256:1".into(),
        how: InstallHow::Build,
    };
    let text = toml::to_string(&rec).unwrap();
    assert_eq!(toml::from_str::<InstalledImage>(&text).unwrap(), rec);
}

#[test]
fn url_contexts_use_the_pinned_build_args() {
    let mut p = pin("", "https://example.com/r.git#abc");
    p.build_args.insert("NEXTPNR_VERSION".into(), "0.8.2-1-gdeadbeef".into());
    match plan(&p, true, Path::new("/h"), "amd64").unwrap() {
        Plan::Build { build_args, .. } => {
            assert_eq!(build_args.get("NEXTPNR_VERSION").map(String::as_str), Some("0.8.2-1-gdeadbeef"))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn local_checkouts_describe_themselves() {
    let args = local_build_args(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(args.is_empty(), "the launcher dir has no nextpnr-xilinx: {args:?}");
}

const TARBALL_PIN: &str = r#"
[tc]
ref = "ghcr.io/x/tc:1"
digest = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
context = "modules/x"

[tc.tarball.amd64]
file = "tc-1-amd64-0123456789ab.tar.zst"
size = 1234
sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
image_id = "sha256:1111111111111111111111111111111111111111111111111111111111111111"
manifest = "sha256:2222222222222222222222222222222222222222222222222222222222222222"
layers_from = "base"
"#;

#[test]
fn a_tarball_for_dockers_arch_wins_over_the_digest() {
    let p = parse_pins(TARBALL_PIN).unwrap().remove("tc").unwrap();
    match plan(&p, false, Path::new("/h"), "amd64").unwrap() {
        Plan::Tarball(t) => {
            assert_eq!(t.file, "tc-1-amd64-0123456789ab.tar.zst");
            assert_eq!(t.layers_from.as_deref(), Some("base"));
        }
        other => panic!("{other:?}"),
    }
    // another architecture falls back to the registry digest
    assert!(matches!(plan(&p, false, Path::new("/h"), "arm64").unwrap(), Plan::Pull(_)));
    // --build-image still builds
    assert!(matches!(plan(&p, true, Path::new("/h"), "amd64").unwrap(), Plan::Build { .. }));
}

#[test]
fn a_tarball_only_for_another_arch_names_what_there_is() {
    let mut p = parse_pins(TARBALL_PIN).unwrap().remove("tc").unwrap();
    p.digest.clear();
    let err = plan(&p, false, Path::new("/h"), "arm64").unwrap_err();
    assert!(err.contains("for arm64 (tarballs: amd64)") && err.contains("--build-image"), "{err}");
}

#[test]
fn malformed_tarball_entries_are_rejected() {
    let bad_sha = TARBALL_PIN.replace("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "abc");
    let p = parse_pins(&bad_sha).unwrap().remove("tc").unwrap();
    assert!(plan(&p, false, Path::new("/h"), "amd64").unwrap_err().contains("sha256"));
    let path = TARBALL_PIN.replace("tc-1-amd64-0123456789ab.tar.zst", "../etc/passwd");
    let p = parse_pins(&path).unwrap().remove("tc").unwrap();
    assert!(plan(&p, false, Path::new("/h"), "amd64").unwrap_err().contains("plain file name"));
    let unknown = TARBALL_PIN.replace("layers_from", "layers");
    assert!(parse_pins(&unknown).is_err());
}

#[test]
fn shipped_tarballs_are_well_formed_and_their_layer_sources_exist() {
    let pins = parse_pins(include_str!("../../../../modules/images.toml")).unwrap();
    for (key, p) in &pins {
        for (arch, t) in &p.tarball {
            t.validate().unwrap_or_else(|e| panic!("[{key}.tarball.{arch}]: {e}"));
            assert!(t.file.contains(&format!("-{arch}-")), "[{key}.tarball.{arch}] file {}", t.file);
            if let Some(dep) = &t.layers_from {
                let d = pins.get(dep).unwrap_or_else(|| panic!("[{key}] layers_from {dep} missing"));
                assert!(d.tarball.contains_key(arch), "[{dep}] has no {arch} tarball for [{key}]");
            }
        }
    }
}

#[test]
fn tarball_marker_round_trips() {
    let rec = InstalledImage {
        reference: "r".into(),
        digest: String::new(),
        image_id: "sha256:1".into(),
        how: InstallHow::Tarball,
    };
    let text = toml::to_string(&rec).unwrap();
    assert!(text.contains("how = \"tarball\""), "{text}");
    assert_eq!(toml::from_str::<InstalledImage>(&text).unwrap(), rec);
}
