//! `shortshift sim`: compile and run the project's testbench (`[sim]` in shortshift.toml)
//! inside the installed toolchain image, through `shortshift run`. No host simulator and
//! no Makefile: iverilog by default, verilator on request.

use crate::ShortshiftHome;
use crate::design_decl::{DesignDecl, SimDecl};
use std::path::Path;

/// The commands to run, in order (pure): compile, then run the simulation.
pub fn commands(sim: &SimDecl, design_sources: &[String]) -> Result<Vec<Vec<String>>, String> {
    let mut sources: Vec<String> = sim.sources.clone();
    for s in design_sources {
        if !sources.contains(s) {
            sources.push(s.clone());
        }
    }
    let top = sim.top.clone();
    let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    match sim.tool.as_deref().unwrap_or("iverilog") {
        "iverilog" => {
            let out = format!("build/sim_{top}");
            let mut compile = v(&["iverilog", "-g2012"]);
            compile.extend(sim.flags.iter().cloned());
            compile.extend(["-s".into(), top, "-o".into(), out.clone()]);
            compile.extend(sources);
            Ok(vec![compile, vec!["vvp".into(), "-n".into(), out]])
        }
        "verilator" => {
            let mut compile = v(&["verilator", "--binary", "--timing", "-sv", "-Wno-fatal"]);
            compile.extend(sim.flags.iter().cloned());
            compile.extend(v(&["--top-module"]));
            compile.push(top);
            compile.extend(v(&["-Mdir", "build/sim_obj", "-o", "Vsim"]));
            compile.extend(sources);
            Ok(vec![compile, vec!["build/sim_obj/Vsim".into()]])
        }
        other => Err(format!("[sim] tool {other:?}: use \"iverilog\" or \"verilator\"")),
    }
}

pub fn sim(home: &ShortshiftHome, project: &Path, verbose: bool) -> Result<i32, String> {
    let project = std::fs::canonicalize(project).map_err(|e| format!("Cannot open project: {e}. Check the project folder."))?;
    let project = project.as_path();
    let path = project.join("shortshift.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let origin = path.display().to_string();
    let mut sim = DesignDecl::parse_sim(&text, &origin)?.ok_or_else(|| {
        format!("{origin} has no [sim] block; add one naming the testbench, e.g.\n  [sim]\n  top = \"tb_top\"\n  sources = [\"tb_top.v\"]")
    })?;
    let mut design = DesignDecl::parse(&text, &origin)?;
    design.sources = crate::sources::resolve(project, &design.sources)?;
    sim.sources = crate::sources::resolve(project, &sim.sources)?;
    std::fs::create_dir_all(project.join("build")).map_err(|e| e.to_string())?;
    let mut output = crate::tool_output::Runner::new(project, "build/sim.log", verbose)?;
    let image = crate::run::image(home)?;
    for (index, cmd) in commands(&sim, &design.sources)?.into_iter().enumerate() {
        let compile = index == 0;
        if verbose { eprintln!("[sim] {}", cmd.join(" ")); }
        let tool = if compile { sim.tool.as_deref().unwrap_or("iverilog") } else if sim.tool.as_deref() == Some("verilator") { "Vsim" } else { "vvp" };
        let stage = match tool {
            "iverilog" => crate::tool_output::Stage("compile", "iverilog"),
            "verilator" => crate::tool_output::Stage("compile", "verilator"),
            "Vsim" => crate::tool_output::Stage("run", "Vsim"),
            _ => crate::tool_output::Stage("run", "vvp"),
        };
        // Keep stdin forwarding, but no container TTY: diagnostics must remain plain text.
        let stdin = match crate::run::Stdin::detect() {
            crate::run::Stdin::Tty => crate::run::Stdin::Pipe,
            other => other,
        };
        let argv = crate::run::argv(project, &image, &cmd, crate::host_uid_gid().as_deref(), stdin)?;
        let status = output.run(std::process::Command::new("docker").args(argv), "sim", Some(stage), &sim.top, "", !compile, compile, &mut std::io::stdout())?;
        if !status.success() { return Ok(status.code().unwrap_or(1)); }
    }
    let waveform = output.waveform.as_ref().filter(|p| project.join(p).is_file());
    let mut details = vec![("log", "build/sim.log")];
    if let Some(w) = waveform {
        details.push(("waveform", w.as_str()));
    }
    println!("{}", crate::style::done_line("sim", None, &details));
    Ok(0)
}

#[cfg(test)]
#[path = "tests/sim_tests.rs"]
mod tests;
