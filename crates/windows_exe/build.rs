//! Embed the Linux launcher the setup copies into WSL, when CI provides it
//! (SHORTSHIFT_EMBED_LINUX=<path to the x86_64-unknown-linux-musl shortshift>). Without
//! it the embedded blob is empty and setup downloads the release binary instead.
//! On Windows targets it also embeds shortshift.manifest (no console when double-clicked).
use std::path::PathBuf;

/// Embed shortshift.manifest: through the MSVC linker, or as a windres resource object for
/// the GNU (mingw) cross build.
fn embed_manifest() {
    let target = std::env::var("TARGET").unwrap();
    if !target.contains("windows") {
        return;
    }
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest = dir.join("shortshift.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let icon = dir.join("shortshift.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let fwd = |p: &std::path::Path| p.display().to_string().replace('\\', "/");
    // 1 = the app icon (Explorer shows the lowest id); 1 24 = the manifest
    let rc_text = format!("1 ICON \"{}\"\n1 24 \"{}\"\n", fwd(&icon), fwd(&manifest));
    if target.contains("msvc") {
        // the resource carries the manifest, so the linker must not add its own
        let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let rc = out.join("shortshift.rc");
        std::fs::write(&rc, rc_text).unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
        embed_resource::compile(&rc, embed_resource::NONE).manifest_required().unwrap();
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc = out.join("manifest.rc");
    let obj = out.join("manifest.o");
    // 1 = CREATEPROCESS_MANIFEST_RESOURCE_ID, 24 = RT_MANIFEST
    std::fs::write(&rc, rc_text).unwrap();
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let st = std::process::Command::new(&windres)
        .args(["-O", "coff", "-i"])
        .arg(&rc)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| panic!("{windres}: {e} (set WINDRES)"));
    assert!(st.success(), "{windres} failed");
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}

fn main() {
    embed_manifest();
    println!("cargo:rerun-if-env-changed=SHORTSHIFT_EMBED_LINUX");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("shortshift-linux");
    match std::env::var("SHORTSHIFT_EMBED_LINUX") {
        Ok(p) if !p.is_empty() => {
            println!("cargo:rerun-if-changed={p}");
            std::fs::copy(&p, &out).expect("SHORTSHIFT_EMBED_LINUX is not readable");
        }
        _ => std::fs::write(&out, b"").unwrap(),
    }
}
