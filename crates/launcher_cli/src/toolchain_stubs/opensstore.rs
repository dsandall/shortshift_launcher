//! `opensstore` — the source/dev toolchain channel.
//!
//! Everything specific to the source flavor lives here: initing the toolchain's submodule
//! in the home checkout, running the repo's OWN in-repo build script, provenance stamping.
//!
//! There is no separate clone and no `--path`: `~/.shortshift` is already a shortshift
//! checkout ([`Home::ensure_repo`]), and this toolchain is its `modules/opensstore`
//! submodule. Driving a dev install off a local checkout is `SHORTSHIFT_HOME=<checkout>`,
//! which lands here with the submodule already in place.

use super::Toolchains;
use crate::{REPO_URL, ShortshiftHome, Toolchain, run_checked};
use std::fs;
use std::path::Path;
use std::process::Command;

const NAME: Toolchains = Toolchains::Opensstore;

/// Install opensstore: by default its prebuilt image (the whole flow runs inside it).
/// `source` instead uses a developer checkout at `modules/opensstore`: init the
/// submodule, then run its OWN in-repo build script.
pub fn install(
    home: &ShortshiftHome,
    branch: Option<&str>,
    build_image: bool,
    source: bool,
    engine: Option<crate::opensstore_driver::Engine>,
) -> Result<crate::opensstore_driver::Engine, String> {
    use crate::opensstore_driver::Engine;
    if home.is_installed(NAME) {
        // say which engine is there and how to switch; never swap it silently
        let have_engine = Engine::installed(home).ok();
        let want_engine = engine.unwrap_or(if source { Engine::Legacy } else { Engine::Himbaechel });
        // asking for what is already there succeeds: setup and scripts re-run installs
        if have_engine == Some(want_engine) {
            println!("toolchain {NAME} is already installed (nextpnr engine {})", want_engine.as_str());
            return Ok(want_engine);
        }
        let have = have_engine.map(Engine::as_str).unwrap_or("unknown");
        let want = want_engine.as_str();
        return Err(format!(
            "toolchain {NAME} is already installed (nextpnr engine: {have}). To install the \
             {want} engine instead, remove {} and run `shortshift install {NAME}{}`",
            home.state_dir(NAME).display(),
            if want == "himbaechel" { String::new() } else { format!(" --engine {want}") }
        ));
    }
    if !source {
        // himbaechel (openXC7/nextpnr) is the default engine; legacy is the opensstore fork
        let engine = engine.unwrap_or(Engine::Himbaechel);
        let img = crate::images::install_keyed(home, NAME, engine.image_key(), build_image)?;
        let got = Engine::installed(home)?;
        if got != engine {
            return Err(format!(
                "the {} pin installed an image whose identity names the {} engine, not {}",
                engine.image_key(),
                got.as_str(),
                engine.as_str()
            ));
        }
        println!(
            "installed {NAME} image {} ({}), nextpnr engine {}",
            img.reference,
            img.image_id,
            engine.as_str()
        );
        return Ok(engine);
    }
    if engine.is_some_and(|e| e != Engine::Legacy) {
        return Err("--source builds the legacy fork checkout; the himbaechel engine installs as an image".into());
    }
    home.ensure_repo(branch)?;
    home.init_toolchain_submodule(NAME)?;
    let dir = home.toolchains_dir().join(NAME.to_string());
    source_build(&dir)?;
    write_source_provenance(home, &dir, branch)?;
    println!(
        "installed source toolchain {NAME} <- {REPO_URL} ({})",
        dir.display()
    );
    Ok(Engine::Legacy)
}

/// Run the toolchain's declared `[source] build` and require it to produce the `[entry]`
/// the driver later execs. The build logic is a repo artifact — shortshift only runs the
/// script the manifest names. Idempotent by the script's own doing: dev-install.sh skips what's built.
fn source_build(dir: &Path) -> Result<(), String> {
    if !dir.join("toolchain.toml").is_file() {
        return Err(format!(
            "{} has no toolchain.toml — the submodule did not check out",
            dir.display()
        ));
    }
    let manifest = Toolchain::load(dir)?;
    let source = manifest.source.as_ref().ok_or_else(|| {
        format!(
            "{}/toolchain.toml has no [source] build — not a source-installable toolchain",
            dir.display()
        )
    })?;
    let mut build = Command::new(dir.join(&source.build));
    build.current_dir(dir);
    run_checked(build, &format!("in-repo build script {}", source.build))?;
    Ok(())
}

fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Stamp a source/dev install with its git provenance + host package snapshot, so a dev
/// build is never confused with a measured one ("metrics must not lie").
///
/// This is ALSO the install marker ([`Home::install_marker`]) — written last, only after
/// `[source] build` succeeded, which is what makes an unbuilt or half-built toolchain read
/// as not-installed. It lands in the manager's state dir, NOT in the toolchain tree: that
/// tree is a submodule, and stamping inside it would leave the submodule dirty.
fn write_source_provenance(
    home: &ShortshiftHome,
    dir: &Path,
    branch: Option<&str>,
) -> Result<(), String> {
    let commit = |cwd: &Path| {
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(cwd)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    };
    let meta = home.state_dir(NAME);
    fs::create_dir_all(&meta).map_err(|e| e.to_string())?;
    let mut text = String::from(
        "# Source/dev toolchain provenance. A dev build is NOT bit-comparable to the\n\
         # measured (binary-flavor) dataset; recorded so it can't be mistaken for one.\n\
         # Two commits: the home checkout, and the toolchain submodule that was built.\n",
    );
    text += &format!("flavor = \"src\"\nurl = {}\n", quote(REPO_URL));
    if let Some(branch) = branch {
        text += &format!("ref = {}\n", quote(branch));
    }
    text += &format!("commit = {}\n", quote(&commit(&home.root)));
    text += &format!("toolchain_commit = {}\n", quote(&commit(dir)));
    fs::write(meta.join("source.toml"), text).map_err(|e| e.to_string())?;
    // best-effort host package snapshot (the src flavor assumes Arch); records installed
    // lib versions the binary release pins. Absent pacman → simply skipped.
    if let Ok(output) = Command::new("pacman").arg("-Q").output()
        && output.status.success()
    {
        let _ = fs::write(meta.join("packages.txt"), output.stdout);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/opensstore_stub_tests.rs"]
mod tests;
