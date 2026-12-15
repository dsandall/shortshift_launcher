//! Quiet progress and a complete, per-invocation subprocess transcript.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage(pub &'static str, pub &'static str);

/// Recognize command starts, not banners or tool names embedded in diagnostics.
pub fn detect(line: &str) -> Option<Stage> {
    let line = line.trim().trim_start_matches("# ");
    // Vivado echoes the Tcl wrapper, not just the command inside its braces.
    let line = if line.starts_with("timed ") {
        line.split_once('{').map(|(_, command)| command.trim()).unwrap_or(line)
    } else { line };
    let mut words = line.split_whitespace();
    let mut first = words.next()?;
    if matches!(first, "python" | "python3" | "env") {
        first = words.next()?;
    }
    let tool = first.rsplit('/').next()?.trim_matches(['\'', '"']);
    Some(match tool {
        "yosys" => Stage("synthesize", "yosys"),
        "nextpnr-xilinx" | "nextpnr-himbaechel" => Stage("place & route", "nextpnr"),
        "fasm2frames" | "fasm2frames.py" | "xc7frames2bit" => Stage("bitstream", "prjxray"),
        "vivado" => Stage("build", "vivado"),
        "synth_design" => Stage("synthesize", "vivado"),
        "opt_design" | "place_design" | "route_design" => Stage("place & route", "vivado"),
        "write_bitstream" => Stage("bitstream", "vivado"),
        "sstore" => Stage("build", "sstore"),
        "iverilog" => Stage("compile", "iverilog"),
        "verilator" => Stage("compile", "verilator"),
        "vvp" => Stage("run", "vvp"),
        _ => return None,
    })
}

/// A warning or error message about the design, for the stage line's count: `Warning:` /
/// `ERROR:` messages, without the ones every build prints whatever the design (Yosys reading
/// its own Xilinx cell models, ABC's notes on its internal netlist, Yosys's closing tally).
pub fn counts_as_warning(line: &str) -> bool {
    (line.contains("Warning:") || line.contains("ERROR:"))
        && !line.contains("/share/yosys/")
        && !line.trim_start().starts_with("ABC:")
}

/// What the tool is doing now, for the live line: a Yosys pass ("3.4. Executing ABC pass."
/// → "ABC"), or a nextpnr step in progress ("Info: Running router2..." → "Running router2").
pub fn activity(line: &str) -> Option<String> {
    let l = line.trim();
    if let Some((num, rest)) = l.split_once(" Executing ")
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        // "ABC pass (technology mapping using ABC)." / "Verilog-2005 frontend: <file>" → the name
        let name = rest.split([':', '(']).next()?.trim().trim_end_matches('.');
        return Some(name.strip_suffix(" pass").unwrap_or(name).to_string());
    }
    let info = l.strip_prefix("Info: ")?;
    info.strip_suffix("...").filter(|s| !s.starts_with(' ')).map(str::to_string)
}

/// `[build] synthesize     yosys     rca_top            1.4s (2 warnings)`: padded first, then
/// coloured, so the columns line up with colour on or off (off: exactly this text).
pub fn format_step(kind: &str, stage: Stage, target: &str, seconds: f64, warnings: usize) -> String {
    use crate::style::{bold, dim, yellow};
    let warning = match warnings {
        0 => String::new(),
        1 => yellow(" (1 warning)"),
        n => yellow(&format!(" ({n} warnings)")),
    };
    format!(
        "{} {} {:<9} {target:<16} {}{warning}",
        dim(&format!("[{kind}]")),
        bold(&format!("{:<14}", stage.0)),
        stage.1,
        dim(&format!("{seconds:>5.1}s"))
    )
}

/// The live line's left part: `[build] place & route  nextpnr`.
fn live_prefix(kind: &str, stage: Option<Stage>) -> String {
    use crate::style::{bold, dim};
    match stage {
        Some(s) => format!("{} {} {:<9}", dim(&format!("[{kind}]")), bold(&format!("{:<14}", s.0)), s.1),
        None => format!("{} {}", dim(&format!("[{kind}]")), bold("starting")),
    }
}

/// Write to the terminal without tearing the live line (it is cleared, then redrawn).
fn emit(live: &Option<indicatif::ProgressBar>, out: &mut dyn Write, bytes: &[u8]) -> std::io::Result<()> {
    match live {
        Some(pb) => pb.suspend(|| {
            out.write_all(bytes)?;
            out.flush()
        }),
        None => {
            out.write_all(bytes)?;
            out.flush()
        }
    }
}

pub struct Runner {
    log: File,
    pub log_path: String,
    pub verbose: bool,
    pub waveform: Option<String>,
    /// Draw a live spinner line for build stages (a terminal, not verbose).
    pub display: bool,
}

impl Runner {
    pub fn new(project: &Path, log_path: &str, verbose: bool) -> Result<Self, String> {
        let path = project.join(log_path);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let log = File::options().create(true).truncate(true).read(true).write(true).open(&path)
            .map_err(|e| format!("Cannot write {log_path}: {e}. Check the folder permissions."))?;
        Ok(Self { log, log_path: log_path.into(), verbose, waveform: None, display: !verbose && crate::style::interactive() })
    }

    /// A shared pipe preserves stdout/stderr write order and avoids two-reader deadlocks.
    /// Commands and their arguments are unchanged; only their output descriptors differ.
    pub fn run(&mut self, cmd: &mut Command, kind: &str, initial: Option<Stage>, top: &str, part: &str,
               live: bool, compiler: bool, out: &mut dyn Write) -> Result<ExitStatus, String> {
        let result = self.capture(cmd, kind, initial, top, part, live, compiler, out);
        result.map_err(|e| format!("[{kind}] output failed: {e} (log: {}). Check the log and folder permissions.", self.log_path))
    }

    fn capture(&mut self, cmd: &mut Command, kind: &str, initial: Option<Stage>, top: &str, part: &str,
               live: bool, compiler: bool, out: &mut dyn Write) -> std::io::Result<ExitStatus> {
        writeln!(self.log, "$ {cmd:?}")?;
        let start_offset = self.log.stream_position()?;
        let (reader, writer) = std::io::pipe()?;
        cmd.stdout(Stdio::from(writer.try_clone()?)).stderr(Stdio::from(writer));
        let child = cmd.spawn();
        // Command owns its configured descriptors; drop them before reading to EOF.
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        let mut child = child?;
        let mut stage = initial;
        let mut since = Instant::now();
        let mut warnings = 0;
        let mut tail = VecDeque::new();
        let mut reader = BufReader::new(reader);
        // the live line: spinner, stage, what the tool is doing now, time in this stage
        let spinner = (self.display && !live).then(|| {
            let pb = indicatif::ProgressBar::with_draw_target(None, indicatif::ProgressDrawTarget::stderr());
            if let Ok(st) = indicatif::ProgressStyle::with_template("{spinner} {prefix} {wide_msg} {elapsed}") {
                pb.set_style(st.tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ "));
            }
            pb.set_prefix(live_prefix(kind, stage));
            pb.enable_steady_tick(std::time::Duration::from_millis(100));
            pb
        });
        let capture = (|| -> std::io::Result<()> {
            // Label the run before the student's first line. Output errors still reap the child.
            if live && !self.verbose {
                if let Some(s) = stage { writeln!(out, "{} {top}", live_prefix(kind, Some(s)))?; }
            }
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                if reader.read_until(b'\n', &mut bytes)? == 0 { break; }
                self.log.write_all(&bytes)?;
                let line = String::from_utf8_lossy(&bytes);
                if kind == "build" {
                    if let Some(next) = detect(&line) {
                        if stage != Some(next) {
                            if let Some(s) = stage {
                                if !self.verbose {
                                    let step = format_step(kind, s, if s.0 == "place & route" { part } else { top }, since.elapsed().as_secs_f64(), warnings);
                                    emit(&spinner, out, format!("{step}\n").as_bytes())?;
                                }
                            }
                            stage = Some(next);
                            since = Instant::now();
                            warnings = 0;
                            if let Some(pb) = &spinner {
                                pb.set_prefix(live_prefix(kind, stage));
                                pb.set_message("");
                                pb.reset_elapsed();
                            }
                        }
                    }
                }
                if counts_as_warning(&line) { warnings += 1; }
                if let (Some(pb), Some(now)) = (&spinner, activity(&line)) { pb.set_message(crate::style::dim(&now)); }
                if let Some(path) = line.trim_end_matches(['\r', '\n']).strip_prefix("VCD info: dumpfile ").and_then(|s| s.strip_suffix(" opened for output.")) {
                    self.waveform = Some(path.trim_end_matches('\r').into());
                }
                if self.verbose || live || line.starts_with("[vault]") { emit(&spinner, out, &bytes)?; }
                tail.push_back(bytes.clone());
                if tail.len() > 25 { tail.pop_front(); }
            }
            self.log.flush()
        })();
        if capture.is_err() { let _ = child.kill(); }
        let status = child.wait()?;
        if let Some(pb) = &spinner { pb.finish_and_clear(); }
        capture?;
        let stage = stage.unwrap_or(Stage("build", "make"));
        if !self.verbose && !live {
            writeln!(out, "{}", format_step(kind, stage, if stage.0 == "place & route" { part } else { top }, since.elapsed().as_secs_f64(), warnings))?;
        }
        if !status.success() {
            use crate::style::{cyan, dim, red};
            writeln!(out, "{} {} {} {}. Read the errors below and fix the reported problem.", dim(&format!("[{kind}]")), red("failed:"), stage.0, dim(&format!("(log: {})", cyan(&self.log_path))))?;
            if !self.verbose && !live {
                if compiler {
                    // Replay the whole compiler transcript, including multi-line diagnostics.
                    self.log.seek(SeekFrom::Start(start_offset))?;
                    let mut bytes = Vec::new();
                    self.log.read_to_end(&mut bytes)?;
                    out.write_all(&bytes)?;
                } else {
                    for bytes in tail { out.write_all(&bytes)?; }
                }
            }
        }
        Ok(status)
    }
}

#[cfg(test)]
#[path = "tests/tool_output_tests.rs"]
mod tests;
