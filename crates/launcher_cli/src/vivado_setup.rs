//! Persist detected Linux Vivado for modules/vivado/vivado.mk, without replacing
//! any user config. No installer, download, default-toolchain change, or success marker.
use crate::vivado_discovery::Detected;
use std::io::Write;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Record {
    Written,
    ExistingConfig,
    NotUsable,
}

pub fn record(root: &Path, found: &Detected) -> Result<Record, String> {
    if !found.usable_from_builds {
        return Ok(Record::NotUsable);
    }
    let path = found
        .path
        .to_str()
        .ok_or("Vivado path is not UTF-8; configure VIVADO_BIN manually")?;
    if path.contains(['\n', '\r']) {
        return Err("Vivado path contains a newline; configure VIVADO_BIN manually".into());
    }
    // This make variable is expanded as a shell command by vivado.mk. Quote for the
    // shell first, then protect make's dollar expansion and comment syntax.
    let quoted = format!("'{}'", path.replace('\'', "'\\''"))
        .replace('$', "$$")
        .replace('#', "\\#");
    let dir = root.join("modules/vivado");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("config.mk"))
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Ok(Record::ExistingConfig);
        }
        Err(e) => return Err(format!("cannot record detected Vivado: {e}")),
    };
    writeln!(
        file,
        "# Detected by shortshift; Vivado itself is installed separately.\nVIVADO_BIN := {quoted}"
    )
    .map_err(|e| format!("cannot record detected Vivado: {e}"))?;
    Ok(Record::Written)
}

#[cfg(test)]
#[path = "tests/vivado_setup_tests.rs"]
mod tests;
