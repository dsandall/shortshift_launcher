use super::*;

#[test]
fn captured_stages_and_format() {
    let stages: Vec<_> = include_str!("quiet_build.txt").lines().filter_map(detect).collect();
    assert_eq!(stages, vec![Stage("synthesize", "yosys"), Stage("place & route", "nextpnr"), Stage("bitstream", "prjxray"), Stage("bitstream", "prjxray")]);
    assert_eq!(format_step("build", stages[0], "rca_top", 1.24, 3), "[build] synthesize     yosys     rca_top            1.2s (3 warnings)");
    assert!(!format_step("sim", Stage("compile", "iverilog"), "tb_rca", 0.0, 0).contains("warnings"));
    let sim: Vec<_> = include_str!("quiet_sim.txt").lines().filter_map(|l| detect(l.strip_prefix("[sim] ").unwrap_or(l))).collect();
    assert_eq!(sim, vec![Stage("compile", "iverilog"), Stage("run", "vvp")]);
    for line in [" | yosys -- banner", "Info: nextpnr finished", "ERROR: yosys failed", "  -p synth_xilinx", "Yosys 0.69"] { assert_eq!(detect(line), None); }
    assert_eq!(detect("# route_design -directive Default"), Some(Stage("place & route", "vivado")));
    assert_eq!(detect("# timed \"synth\" { synth_design -top $env(TOP)"), Some(Stage("synthesize", "vivado")));
    assert_eq!(detect("timed \"bitstream\" { write_bitstream -force top.bit }"), Some(Stage("bitstream", "vivado")));
}

#[cfg(unix)]
#[test]
fn runner_logs_both_streams_and_replays_failures() {
    let dir = std::env::temp_dir().join(format!("ss-quiet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut runner = Runner::new(&dir, "build/build.log", false).unwrap();
    let mut out = Vec::new();
    let status = runner.run(Command::new("sh").args(["-c", "printf 'yosys -p synth\nWarning: test\n'; printf 'nextpnr-xilinx --device test\nERROR: failed\n' >&2; exit 7"]), "build", None, "top", "part", false, false, &mut out).unwrap();
    assert_eq!(status.code(), Some(7));
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("synthesize"));
    assert!(text.contains("(1 warning)"));
    assert!(text.contains("failed: place & route"));
    let log = std::fs::read_to_string(dir.join("build/build.log")).unwrap();
    assert!(log.contains("Warning: test\nnextpnr"));
    assert!(log.ends_with("ERROR: failed\n"));
    let mut runner = Runner::new(&dir, "build/build.log", false).unwrap();
    let mut out = Vec::new();
    runner.run(Command::new("sh").args(["-c", "i=0; while [ $i -lt 40 ]; do echo diagnostic-$i; i=$((i+1)); done; exit 2"]), "sim", Some(Stage("compile", "iverilog")), "tb", "", false, true, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("diagnostic-0\n") && text.contains("diagnostic-39\n"));
    assert!(!std::fs::read_to_string(dir.join("build/build.log")).unwrap().contains("Warning: test"));
    // Build failures show only the last 25 child lines, including an unterminated line.
    let mut out = Vec::new();
    runner.run(Command::new("sh").args(["-c", "i=0; while [ $i -lt 40 ]; do echo tail-$i; i=$((i+1)); done; printf last; exit 9"]), "build", None, "top", "part", false, false, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("tail-15\n"));
    assert!(text.contains("tail-16\n") && text.ends_with("last"));
    // Testbench text is live and byte-for-byte intact in both quiet and verbose mode.
    let student = include_str!("quiet_sim.txt").lines().skip(2).collect::<Vec<_>>().join("\n") + "\n";
    for verbose in [false, true] {
        runner.verbose = verbose;
        let mut out = Vec::new();
        runner.run(Command::new("sh").args(["-c", "printf '%s' \"$1\"", "sh", &student]), "sim", Some(Stage("run", "vvp")), "tb_rca", "", true, false, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.ends_with(&student));
        if verbose { assert_eq!(text, student); }
        else { assert!(text.starts_with("[sim] run")); }
        assert_eq!(runner.waveform.as_deref(), Some("build/rca.vcd"));
    }
    // Successful fixture replay has one summary per stage, not one per bitgen tool.
    runner.verbose = false;
    let mut out = Vec::new();
    runner.run(Command::new("sh").args(["-c", "printf '%s' \"$1\"", "sh", include_str!("quiet_build.txt")]), "build", None, "rca_top", "xc7a50tcpg236-1", false, false, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 3);
    assert!(!text.contains("warning"), "Yosys's own cell-library warnings do not count: {text}");
    assert!(text.contains("xc7a50tcpg236-1"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_design_messages_count_as_warnings() {
    assert!(counts_as_warning("rca.v:12: Warning: Replacing memory with list of registers."));
    assert!(counts_as_warning("ERROR: Module `foo' not found!"));
    for noise in [
        "/usr/local/bin/../share/yosys/xilinx/cells_sim.v:84: Warning: Yosys has only limited support for tri-state logic at the moment.",
        "ABC: Warning: The network is combinational.",
        "Warnings: 1 unique messages, 2 total",
        "Info: no Warning here",
    ] {
        assert!(!counts_as_warning(noise), "{noise}");
    }
}

#[test]
fn activity_names_what_the_tool_is_doing() {
    assert_eq!(activity("3. Executing SYNTH_XILINX pass.").as_deref(), Some("SYNTH_XILINX"));
    assert_eq!(activity("3.48. Executing ABC pass (technology mapping using ABC).").as_deref(), Some("ABC"));
    assert_eq!(activity("1. Executing Verilog-2005 frontend: /usr/share/yosys/xilinx/cells_sim.v").as_deref(), Some("Verilog-2005 frontend"));
    assert_eq!(activity("Info: Running router2...").as_deref(), Some("Running router2"));
    assert_eq!(activity("Info: Packing global buffers...").as_deref(), Some("Packing global buffers"));
    for quiet in ["Info: Program finished normally.", "Info:     iter=3 ...", "Generating RTLIL representation for module `\\GND'.", "-- Executing script --"] {
        assert_eq!(activity(quiet), None, "{quiet}");
    }
}

#[test]
fn closing_lines_are_plain_text_off_a_terminal() {
    // the test harness's stdout is not a terminal: no colour, the parsable form
    assert_eq!(crate::style::done_line("build", Some("build/opensstore/rca_top.bit"), &[("log", "build/opensstore/build.log")]),
               "[build] done: build/opensstore/rca_top.bit (log: build/opensstore/build.log)");
    assert_eq!(crate::style::done_line("sim", None, &[("log", "build/sim.log"), ("waveform", "build/rca.vcd")]),
               "[sim] done (log: build/sim.log, waveform: build/rca.vcd)");
}

