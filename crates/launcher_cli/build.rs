//! Embed the launcher's support files (image pins, the Vivado and openxc7 make layers,
//! the STA host scripts, report parsers, examples) so an install needs no git checkout.
//! `ShortshiftHome::ensure_home` unpacks them; a home that IS a git checkout uses its own.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Repo-relative paths (files, or directories taken whole).
const SHARE: &[&str] = &[
    "modules/images.toml",
    // the crates opensstore's engine depends on: its image build takes them as the
    // `shortshift` build context instead of fetching this repo
    "crates/Dockerfile",
    "crates/.dockerignore",
    "crates/svelab",
    "crates/shortshift-contract",
    // image build contexts, for `install --build-image` from a non-checkout home
    "images/base/Dockerfile",
    "images/base/slang-server.LICENSE",
    "images/chipdb/Dockerfile",
    "images/chipdb/Dockerfile.himbaechel",
    "modules/openxc7/Dockerfile",
    "modules/openxc7/Dockerfile.legacy",
    // the himbaechel nextpnr recipe the openxc7 Dockerfile builds (lock, patches, scripts)
    "modules/openxc7/himbaechel",
    "modules/vivado/toolchain.toml",
    "modules/vivado/vivado.mk",
    "modules/vivado/vivado.tcl",
    "modules/vivado/config.mk.example",
    "modules/openxc7/toolchain.toml",
    "modules/openxc7/openxc7.mk",
    "modules/sta",
    "scripts/toolchains",
    "examples",
];

/// Build/scratch trees never shipped.
const SKIP: &[&str] = &["build", "out", ".sstore", ".vault", "__pycache__", "stage", "tree"];

fn walk(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let p = root.join(rel);
    if p.is_file() {
        out.push(rel.to_path_buf());
        return;
    }
    let Ok(rd) = fs::read_dir(&p) else {
        panic!("share path {} is missing", p.display());
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) || name.ends_with(".jar") || name.ends_with(".db") {
            continue;
        }
        walk(root, &rel.join(&name), out);
    }
}

fn main() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();   // crates/launcher_cli -> the repo
    let mut files = Vec::new();
    for s in SHARE {
        println!("cargo:rerun-if-changed={}", repo.join(s).display());
        walk(&repo, Path::new(s), &mut files);
    }
    // a stamp over every path and byte, so a changed launcher re-unpacks
    let mut stamp: u64 = 0xcbf29ce484222325;
    let mut fnv = |b: &[u8]| {
        for x in b {
            stamp ^= *x as u64;
            stamp = stamp.wrapping_mul(0x100000001b3);
        }
    };
    let out_path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("share.rs");
    let mut out = fs::File::create(&out_path).unwrap();
    writeln!(out, "pub static SHARE: &[(&str, &[u8], bool)] = &[").unwrap();
    for f in &files {
        let abs = repo.join(f);
        let bytes = fs::read(&abs).unwrap();
        let exec = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(&abs).unwrap().permissions().mode() & 0o111 != 0
        };
        fnv(f.to_string_lossy().as_bytes());
        fnv(&bytes);
        writeln!(
            out,
            "    ({:?}, include_bytes!({:?}), {exec}),",
            f.to_string_lossy(),
            abs.display().to_string()
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();
    writeln!(out, "pub const SHARE_STAMP: &str = \"{stamp:016x}\";").unwrap();
}
