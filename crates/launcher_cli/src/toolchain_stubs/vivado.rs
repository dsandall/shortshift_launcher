//! `vivado` — a secondary toolchain. A thin wrapper around an external Vivado install,
//! tracked in the repo at `modules/vivado`, so the home checkout already carries it:
//! `install vivado` has nothing to fetch and only needs to bootstrap + confirm.
//!
//! Vivado itself is NOT installed here — that's what `config.mk` (VIVADO_BIN) is for, and
//! it stays the toolchain's business, not the manager's.

use super::Toolchains;
use crate::ShortshiftHome;

const NAME: Toolchains = Toolchains::Vivado;

pub fn install(home: &ShortshiftHome) -> Result<(), String> {

    let dir = home.toolchains_dir().join(NAME.to_string());
    if !dir.join("toolchain.toml").is_file() {
        return Err(format!(
            "the checkout has no toolchain at {} — is the home a shortshift checkout?",
            dir.display()
        ));
    }
    // `list` shows vivado from now on (its manifest is in every home; Vivado is the user's)
    let marker = home.vivado_marker();
    if let Some(d) = marker.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    }
    std::fs::write(&marker, b"").map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    println!("toolchain {NAME} ready at {}", dir.display());
    println!(
        "note: Vivado itself is external — point VIVADO_BIN at it in {}/config.mk \
         (copy config.mk.example)",
        dir.display()
    );
    Ok(())
}
