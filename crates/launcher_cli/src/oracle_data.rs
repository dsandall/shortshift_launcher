//! oracle_data — the Vivado STA oracle's per-part data as installable packages, one per
//! part: the fasm2bels connection database and RapidWright's device database. The STA
//! image bakes in the xc7a50t's (the study device; the 35T is the same die), so those parts
//! need no package and their oracle readings keep their keys.
//!
//! `install` builds `modules/sta/Dockerfile.oracle-data` on the installed STA image for the
//! part and unpacks it into `<state>/oracle/<part>/`: `conn.db`,
//! `rapidwright/<die>_db.dat(.md5)` (sha-pinned in `modules/sta/oracle_data.sha256`)
//! and `identity.json`. `vault collect` installs it on demand; `sstore oracle
//! --oracle-data DIR` hashes both files into the reading's key, and `run_sta.sh` /
//! `sta_fidelity.sh` take the part from it (`STA_ORACLE_DATA`).
//!
//! A package is per PART, speed grade included: Vivado times the checkpoint at the part
//! fasm2bels writes into it, so a -1 package must not time a -2 design.

use crate::images::InstalledImage;
use crate::ShortshiftHome;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `identity.json` of an unpacked package (written by `oracle_data_identity.py`, plus the
/// STA image the launcher built it on).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub schema: u32,
    pub part: String,
    pub family: String,
    pub die: String,
    pub conn_db: String,
    pub conn_db_sha256: String,
    pub rapidwright_device: String,
    pub rapidwright_device_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sta_image_id: Option<String>,
}

/// Whether the STA image already carries `part`'s data (the study device, xc7a50t/35t).
pub fn in_image(part: &str) -> bool {
    crate::chipdb::is_study_device(part)
}

pub fn dir(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("oracle")
}

/// A part's package directory: the part as written, lower-cased (speed grade kept).
pub fn part_dir(home: &ShortshiftHome, part: &str) -> PathBuf {
    dir(home).join(part.to_ascii_lowercase())
}

/// The installed package for `part`: its directory and identity. Both files must exist
/// and the package must be for this exact part.
pub fn installed(home: &ShortshiftHome, part: &str) -> Option<(PathBuf, Identity)> {
    let d = part_dir(home, part);
    let ident: Identity =
        serde_json::from_str(&fs::read_to_string(d.join("identity.json")).ok()?).ok()?;
    (ident.part.eq_ignore_ascii_case(part)
        && d.join(&ident.conn_db).is_file()
        && d.join(&ident.rapidwright_device).is_file())
    .then_some((d, ident))
}

fn run(mut c: Command, what: &str) -> Result<String, String> {
    let out = c.output().map_err(|e| format!("cannot run {what}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Check an unpacked package's files against its identity.json.
pub fn verify(d: &Path, ident: &Identity) -> Result<(), String> {
    for (file, want) in [
        (&ident.conn_db, &ident.conn_db_sha256),
        (&ident.rapidwright_device, &ident.rapidwright_device_sha256),
    ] {
        let got = svelab::sha256_file(&d.join(file))
            .map_err(|e| format!("cannot hash {}: {e}", d.join(file).display()))?;
        if &got != want {
            return Err(format!(
                "oracle data {}: {file} sha256 {got} != identity's {want}",
                d.display()
            ));
        }
    }
    Ok(())
}

/// Build the package for `part` on the installed STA image `sta` and unpack it.
pub fn install(
    home: &ShortshiftHome,
    part: &str,
    sta: &InstalledImage,
) -> Result<(PathBuf, Identity), String> {
    if in_image(part) {
        return Err(format!("{part}'s oracle data is in the STA image; nothing to install"));
    }
    let part = part.to_ascii_lowercase();
    // the image is named by its ref in FROM; it must still be the installed image
    let mut i = Command::new("docker");
    i.args(["image", "inspect", "-f", "{{.Id}}", &sta.reference]);
    let id = run(i, "docker image inspect")?;
    if id != sta.image_id {
        return Err(format!(
            "{} is {id}, not the installed STA image {} — reinstall the sta add-on",
            sta.reference, sta.image_id
        ));
    }
    let ctx = home.root.join("modules/sta");
    let tag = format!("shortshift-oracle-data:{part}");
    println!("building the STA oracle data for {part} (one-time; a large device takes a while)");
    let mut b = Command::new("docker");
    b.args(["build", "-f"])
        .arg(ctx.join("Dockerfile.oracle-data"))
        .args(["--build-arg", &format!("STA_IMAGE={}", sta.reference)])
        .args(["--build-arg", &format!("PART={part}"), "-t", &tag])
        .arg(&ctx);
    let status = b.status().map_err(|e| format!("cannot run docker build: {e}"))?;
    if !status.success() {
        return Err(format!("docker build of the {part} oracle data failed ({status})"));
    }
    let mut c = Command::new("docker");
    c.args(["create", &tag, "/none"]);
    let cid = run(c, "docker create")?;
    let d = part_dir(home, &part);
    let tmp = d.with_extension("partial");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(dir(home)).map_err(|e| format!("cannot create {}: {e}", dir(home).display()))?;
    let mut cp = Command::new("docker");
    cp.args(["cp", &format!("{cid}:/oracle")]).arg(&tmp);
    let copied = run(cp, "docker cp");
    let mut rm = Command::new("docker");
    rm.args(["rm", &cid]);
    let _ = run(rm, "docker rm");
    // the unpacked copy is what runs; drop the (several-GB) image layer
    let mut rmi = Command::new("docker");
    rmi.args(["rmi", &tag]);
    let _ = run(rmi, "docker rmi");
    copied?;
    let path = tmp.join("identity.json");
    let mut ident: Identity = serde_json::from_str(
        &fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?,
    )
    .map_err(|e| format!("invalid {}: {e}", path.display()))?;
    if ident.part != part {
        return Err(format!("oracle data was built for {}, not {part}", ident.part));
    }
    verify(&tmp, &ident)?;
    ident.sta_image_id = Some(sta.image_id.clone());
    fs::write(&path, serde_json::to_string_pretty(&ident).unwrap() + "\n")
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let _ = fs::remove_dir_all(&d);
    fs::rename(&tmp, &d).map_err(|e| format!("cannot move the package into {}: {e}", d.display()))?;
    Ok((d, ident))
}

/// Install `part`'s package unless it is already there.
pub fn ensure(
    home: &ShortshiftHome,
    part: &str,
    sta: &InstalledImage,
) -> Result<(PathBuf, Identity), String> {
    match installed(home, part) {
        Some(found) => Ok(found),
        None => install(home, part, sta),
    }
}

#[cfg(test)]
#[path = "tests/oracle_data_tests.rs"]
mod tests;
