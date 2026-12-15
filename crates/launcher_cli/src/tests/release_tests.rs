use super::*;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

#[test]
fn versions_parse_with_or_without_v() {
    assert_eq!(v("0.2.0"), Version { major: 0, minor: 2, patch: 0, pre: None });
    assert_eq!(v("v1.10.3"), Version { major: 1, minor: 10, patch: 3, pre: None });
    assert_eq!(v(" 0.3.0-rc.1\n").pre.as_deref(), Some("rc.1"));
    assert_eq!(v("v0.2.0").to_string(), "0.2.0");
    assert_eq!(v("0.2.0").folder(), "v0.2.0");
}

#[test]
fn malformed_versions_are_rejected() {
    for bad in ["", "1", "1.2", "1.2.3.4", "a.b.c", "1.2.x", "01.2.3", "1.2.3-", "1.2.3-r c", "-1.2.3", "1..3"] {
        assert!(Version::parse(bad).is_err(), "{bad:?} parsed");
    }
}

#[test]
fn versions_compare_numerically_and_prereleases_sort_first() {
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("1.0.0") > v("0.99.99"));
    assert!(v("0.2.1") > v("0.2.0"));
    assert!(v("0.3.0-rc.1") < v("0.3.0"));
    assert!(v("0.3.0-rc.2") < v("0.3.0-rc.10"));
    assert!(v("0.3.0-alpha") < v("0.3.0-beta"));
    assert!(v("0.3.0-1") < v("0.3.0-alpha"));
    assert!(v("0.3.0-rc") < v("0.3.0-rc.1"));
    assert_eq!(v("v0.2.0"), v("0.2.0"));
}

#[test]
fn this_launchers_version_parses() {
    assert_eq!(Version::current().to_string(), VERSION);
}

#[test]
fn version_file_takes_the_first_real_line() {
    assert_eq!(parse_version_file("0.2.1\n").unwrap(), v("0.2.1"));
    assert_eq!(parse_version_file("# newest release\n\nv0.3.0\n").unwrap(), v("0.3.0"));
    assert!(parse_version_file("\n# nothing\n").is_err());
    assert!(parse_version_file("<html>not found</html>").is_err());
}

#[test]
fn sha_files_in_sha256sum_or_bare_form() {
    let hex = "80626e61198a1cdef87010d506ba233a8e122e8f86ace05ac17753814345fdfc";
    assert_eq!(parse_sha_file(&format!("{hex}  shortshift-x86_64-unknown-linux-musl.tar.gz\n")).unwrap(), hex);
    assert_eq!(parse_sha_file(&hex.to_uppercase()).unwrap(), hex);
    assert!(parse_sha_file("abc  file").is_err());
    assert!(parse_sha_file("").is_err());
}

#[test]
fn targets_match_install_sh() {
    assert_eq!(target_for("linux", "x86_64"), Some("x86_64-unknown-linux-musl"));
    assert_eq!(target_for("linux", "aarch64"), Some("aarch64-unknown-linux-musl"));
    assert_eq!(target_for("macos", "aarch64"), Some("aarch64-apple-darwin"));
    assert_eq!(target_for("macos", "x86_64"), Some("x86_64-apple-darwin"));
    assert_eq!(target_for("windows", "x86_64"), None);
    // install.sh names the same Linux assets; on macOS it says there is no release yet
    // (the darwin targets stay for `update` once one is published)
    let sh = include_str!("../../../../packaging/install.sh");
    for t in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        assert!(sh.contains(t), "install.sh lacks {t}");
    }
    assert!(sh.contains("no macOS release yet"));
}

#[test]
fn release_urls_use_github_and_mirror_layouts() {
    let r = Release { base: DEFAULT_RELEASE_URL.into() };
    assert_eq!(r.url("latest", "VERSION"), format!("{DEFAULT_RELEASE_URL}/latest/download/VERSION"));
    assert_eq!(r.url(&v("0.2.0").folder(), "images.toml"), format!("{DEFAULT_RELEASE_URL}/download/v0.2.0/images.toml"));

    let mirror = Release { base: "https://example.org/dl/shortshift".into() };
    assert_eq!(mirror.url("latest", "VERSION"), "https://example.org/dl/shortshift/latest/VERSION");
    assert_eq!(mirror.url(&v("0.2.0").folder(), "images.toml"), "https://example.org/dl/shortshift/v0.2.0/images.toml");
}

#[cfg(unix)]
#[test]
fn replace_exe_swaps_the_file_atomically() {
    let d = std::env::temp_dir().join(format!("ss-release-test-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let (old, new) = (d.join("shortshift"), d.join("new"));
    std::fs::write(&old, b"old").unwrap();
    std::fs::write(&new, b"new").unwrap();
    std::os::unix::fs::symlink("shortshift", d.join("ss")).unwrap();
    replace_exe(&new, &old).unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"new");
    assert_eq!(std::fs::read(d.join("ss")).unwrap(), b"new", "the ss link follows");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&old).unwrap().permissions().mode() & 0o777, 0o755);
    let leftovers: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).collect();
    assert!(leftovers.is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}
