//! `openxc7` — the default toolchain, submodule'd into the repo at `modules/openxc7`
//! (dsandall/openxc7_install), where it ships its own manifest + `build` entry. So the
//! whole install is: bootstrap the home checkout, init the submodule. Whatever it needs
//! from OUTSIDE the repo is its own business, not the manager's.

use super::Toolchains;
use crate::ShortshiftHome;

const NAME: Toolchains = Toolchains::Openxc7;

pub fn install(home: &ShortshiftHome, build_image: bool) -> Result<(), String> {
    home.reject_if_installed(NAME)?;
    if home.is_checkout() {
        home.init_toolchain_submodule(NAME)?;
    }
    let dir = home.toolchains_dir().join(NAME.to_string());
    if !dir.join("toolchain.toml").is_file() {
        return Err(format!(
            "{} checked out, but it ships no toolchain.toml — not an installable toolchain \
             yet (it needs the manifest naming an [entry] build)",
            dir.display()
        ));
    }
    let img = crate::images::install(home, NAME, build_image)?;
    println!(
        "toolchain {NAME} ready at {} (image {} {})",
        dir.display(),
        img.reference,
        img.image_id
    );
    Ok(())
}
