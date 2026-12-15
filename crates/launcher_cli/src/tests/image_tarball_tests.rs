use super::*;
use crate::testutil::{have, scratch};

fn tarball(file: &str, content: &[u8]) -> Tarball {
    Tarball {
        file: file.into(),
        sha256: sha_of(content),
        image_id: format!("sha256:{}", "1".repeat(64)),
        manifest: format!("sha256:{}", "2".repeat(64)),
        layers_from: None,
        size: Some(content.len() as u64),
    }
}

// the launcher's own hashing primitive, on bytes written to a scratch file
fn sha_of(content: &[u8]) -> String {
    // one directory per call: tests run in parallel and scratch() clears its directory
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = scratch(&format!("tarball-sha-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let f = d.join("x");
    fs::write(&f, content).unwrap();
    svelab::sha256_file(&f).unwrap()
}

#[test]
fn validate_rejects_paths_and_malformed_digests() {
    let ok = tarball("t-amd64-abc.tar.zst", b"x");
    assert!(ok.validate().is_ok());
    for f in ["", "../t", "a/b", "a\\b", ".hidden"] {
        assert!(Tarball { file: f.into(), ..ok.clone() }.validate().is_err(), "{f:?}");
    }
    assert!(Tarball { sha256: "ABC".into(), ..ok.clone() }.validate().is_err());
    assert!(Tarball { image_id: "1111".into(), ..ok.clone() }.validate().is_err());
    assert!(Tarball { manifest: format!("sha512:{}", "2".repeat(64)), ..ok }.validate().is_err());
}

#[test]
fn either_store_kinds_id_is_accepted_and_nothing_else() {
    let t = tarball("t-amd64-abc.tar.zst", b"x");
    // graphdriver daemons report the config digest, containerd-store daemons the manifest's
    assert_eq!(check_loaded("r:1", &t, Some(&t.image_id)), Ok(t.image_id.clone()));
    assert_eq!(check_loaded("r:1", &t, Some(&t.manifest)), Ok(t.manifest.clone()));
    let other = format!("sha256:{}", "3".repeat(64));
    let err = check_loaded("r:1", &t, Some(&other)).unwrap_err();
    assert!(err.contains("not the image this pin names") && err.contains(&other), "{err}");
    assert!(check_loaded("r:1", &t, None).unwrap_err().contains("no image r:1"));
}

#[test]
fn a_cached_tarball_is_used_without_downloading() {
    let cache = scratch("tarball-cache-hit");
    let t = tarball("t-amd64-abc.tar.zst", b"image bytes");
    fs::write(cache.join(&t.file), b"image bytes").unwrap();
    // an unreachable URL: a download attempt would fail
    assert_eq!(fetch(&cache, "http://127.0.0.1:9/none", &t), Ok(cache.join(&t.file)));
}

#[test]
fn a_cached_tarball_with_the_wrong_sha_is_an_error_and_is_left_alone() {
    let cache = scratch("tarball-cache-bad");
    let t = tarball("t-amd64-abc.tar.zst", b"image bytes");
    fs::write(cache.join(&t.file), b"something else").unwrap();
    let err = fetch(&cache, "http://127.0.0.1:9/none", &t).unwrap_err();
    assert!(err.contains("the pin says") && err.contains("delete it"), "{err}");
    assert_eq!(fs::read(cache.join(&t.file)).unwrap(), b"something else");
}

#[test]
fn a_missing_tarball_downloads_into_the_cache() {
    if !have("curl") {
        return;
    }
    let release = scratch("tarball-release");
    let cache = scratch("tarball-dl-cache").join("image-cache");
    let t = tarball("t-amd64-abc.tar.zst", b"image bytes");
    fs::write(release.join(&t.file), b"image bytes").unwrap();
    let url = format!("file://{}", release.display());
    assert_eq!(fetch(&cache, &url, &t), Ok(cache.join(&t.file)));
    assert_eq!(fs::read(cache.join(&t.file)).unwrap(), b"image bytes");
    assert!(!cache.join(format!("{}.part", t.file)).exists());
}

#[test]
fn a_corrupt_download_is_refused_and_not_kept() {
    if !have("curl") {
        return;
    }
    let release = scratch("tarball-release-bad");
    let cache = scratch("tarball-dl-bad");
    let t = tarball("t-amd64-abc.tar.zst", b"image bytes");
    fs::write(release.join(&t.file), b"tampered bytes").unwrap();
    let err = fetch(&cache, &format!("file://{}", release.display()), &t).unwrap_err();
    assert!(err.contains("corrupt") && err.contains("Put t-amd64-abc.tar.zst in"), "{err}");
    assert!(!cache.join(&t.file).exists());
    assert!(!cache.join(format!("{}.part", t.file)).exists());
}
