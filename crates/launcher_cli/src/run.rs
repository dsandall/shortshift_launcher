//! `shortshift run -- <cmd>`: run a command inside an installed toolchain image, with the
//! project's parent mounted at its own path and the project as the working directory.
//! It gives every host the image's tools (iverilog, vvp, yosys, openFPGALoader, python)
//! without installing them; the examples' `make sim` uses it.

use crate::ShortshiftHome;
use crate::toolchain_stubs::Toolchains;
use std::io::IsTerminal;
use std::path::Path;
use std::process::Command;

/// The image `run` uses: openxc7's when installed, else opensstore's.
pub fn image(home: &ShortshiftHome) -> Result<String, String> {
    for t in [Toolchains::Openxc7, Toolchains::Opensstore] {
        if let Some(i) = crate::images::installed(home, t)? {
            return Ok(i.image_id);
        }
    }
    Err("No toolchain image is installed. Run `shortshift install openxc7` first."
        .into())
}

/// How the container attaches to this process's stdin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stdin {
    /// Not attached (prepare hooks; a terminal stdin with redirected output, where an
    /// attached `docker run -i` in a background process group gets the job stopped).
    None,
    /// `-i`: piped data.
    Pipe,
    /// `-it`: an interactive terminal on both ends.
    Tty,
}

impl Stdin {
    pub fn detect() -> Stdin {
        match (std::io::stdin().is_terminal(), std::io::stdout().is_terminal()) {
            (true, true) => Stdin::Tty,
            (true, false) => Stdin::None,
            (false, _) => Stdin::Pipe,
        }
    }
}

/// The `docker run` argv (pure).
pub fn argv(project: &Path, image: &str, cmd: &[String], uid_gid: Option<&str>, stdin: Stdin) -> Result<Vec<String>, String> {
    let (prog, rest) = cmd.split_first().ok_or("nothing to run: `shortshift run -- <command>`")?;
    let root = project
        .parent()
        .filter(|p| p.parent().is_some())
        .ok_or_else(|| format!("project {} needs a parent directory to mount", project.display()))?;
    let mut a: Vec<String> = vec!["run".into(), "--rm".into()];
    match stdin {
        Stdin::None => {}
        Stdin::Pipe => a.push("-i".into()),
        Stdin::Tty => a.extend(["-i".into(), "-t".into()]),
    }
    if let Some(ug) = uid_gid {
        a.extend(["-u".into(), ug.into()]);
    }
    a.extend([
        "-e".into(),
        "HOME=/tmp".into(),
        "-v".into(),
        format!("{0}:{0}", root.display()),
        "-w".into(),
        project.display().to_string(),
        "--entrypoint".into(),
        prog.clone(),
        image.into(),
    ]);
    a.extend(rest.iter().cloned());
    Ok(a)
}

pub fn run(home: &ShortshiftHome, project: &Path, cmd: &[String]) -> Result<i32, String> {
    let project = std::fs::canonicalize(project)
        .map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;
    let image = image(home)?;
    let a = argv(&project, &image, cmd, crate::host_uid_gid().as_deref(), Stdin::detect())?;
    let status = Command::new("docker")
        .args(&a)
        .status()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// Always pipe, never allocate a terminal or write status messages to stdout.
/// Mount at the same absolute host path, not the build driver's /repo mapping.
/// The editor must launch this with the workspace as its working directory.
pub fn lsp(home: &ShortshiftHome, project: &Path) -> Result<i32, String> {
    if !project.is_absolute() {
        return Err("LSP workspace must be absolute".into());
    }
    let mut a = argv(project, &image(home)?, &["slang-server".into()],
        crate::host_uid_gid().as_deref(), Stdin::Pipe)?;
    a.splice(1..1, ["-m".into(), "10G".into()]);
    // a shortshift project opens its own build in slang (hierarchy, waveform links) with no
    // "Select build file": build/slang.f from shortshift.toml, named by a config the
    // server finds as its user config (HOME=/tmp in the container)
    if let Ok(Some(fl)) = slang_filelist(project) {
        let build = project.join("build");
        if std::fs::create_dir_all(&build).is_ok() && std::fs::write(build.join("slang.f"), fl).is_ok() {
            // absolute: a user-level config's relative paths are not taken from the project
            let cfg = build.join("slang-server.json");
            let fl = build.join("slang.f").display().to_string();
            let json = format!("{{ \"build\": {} }}\n", serde_json::to_string(&fl).unwrap_or_default());
            if std::fs::write(&cfg, json).is_ok() {
                let at = a.iter().position(|x| x == "--entrypoint").unwrap_or(a.len());
                a.splice(at..at, ["-v".into(), format!("{}:/tmp/.slang/server.json:ro", cfg.display())]);
            }
        }
    }
    let status = Command::new("docker").args(a).status()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// The slang filelist for a project with a shortshift.toml: `--top`, then each source (the
/// testbench's when there is a `[sim]`, so the hierarchy matches the waveform's paths).
/// `None` for a folder that is not a shortshift project.
pub fn slang_filelist(project: &Path) -> Result<Option<String>, String> {
    let path = project.join("shortshift.toml");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(None) };
    let origin = path.display().to_string();
    let design = crate::design_decl::DesignDecl::parse(&text, &origin)?;
    let mut files = crate::sources::resolve(project, &design.sources)?;
    let mut top = design.top.clone();
    if let Some(sim) = crate::design_decl::DesignDecl::parse_sim(&text, &origin)? {
        for f in crate::sources::resolve(project, &sim.sources)? {
            if !files.contains(&f) {
                files.push(f);
            }
        }
        top = sim.top;
    }
    // a default timescale: slang (unlike Icarus) rejects a design where the testbench sets
    // `timescale and the design files do not, which beginners' code does all the time
    let mut out = format!("--top {top}\n--timescale 1ns/1ps\n");
    for f in files {
        out.push_str(&f);
        out.push('\n');
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "tests/run_tests.rs"]
mod tests;
