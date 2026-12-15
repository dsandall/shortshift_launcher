//! vault_auto_tests — the recorder's parsers (the env→option-point derivation moved to
//! opensstore's `sstore vault point`; the rest of auto.rs is exercised live on real builds).

use super::*;

// ── vivado native timing parser ─────────────────────────────────────────────

const VIVADO_RPT: &str = "\
------------------------------------------------------------------------------------
| Clock Summary
| -------------
------------------------------------------------------------------------------------

Clock   Waveform(ns)       Period(ns)      Frequency(MHz)
-----   ------------       ----------      --------------
clk     {0.000 5.000}      10.000          100.000
  sclk  {0.000 10.000}     20.000          50.000


------------------------------------------------------------------------------------
| Intra Clock Table
| -----------------
------------------------------------------------------------------------------------

Clock             WNS(ns)      TNS(ns)  TNS Failing Endpoints  TNS Total Endpoints      WHS(ns)      THS(ns)  THS Failing Endpoints  THS Total Endpoints
-----             -------      -------  ---------------------  -------------------      -------      -------  ---------------------  -------------------
clk                 4.590        0.000                      0                  118        0.199        0.000                      0                  118
  sclk             -2.315     -453.559                    309                 4852        0.042        0.000                      0                 4852
";

#[test]
fn vivado_timing_parses_critical_clock_first() {
    let clocks = parse_vivado_timing(VIVADO_RPT).unwrap();
    assert_eq!(clocks.len(), 2);
    // critical first: sclk fmax = 1000/(20 − (−2.315)) = 44.81 < clk 1000/(10 − 4.59) = 184.84
    assert_eq!(clocks[0].name, "sclk");
    assert_eq!(clocks[0].fmax_mhz, 44.81);
    assert_eq!(clocks[0].wns_ns, -2.315);
    assert_eq!(clocks[1].name, "clk");
    assert_eq!(clocks[1].fmax_mhz, 184.84);
    assert_eq!(clocks[1].whs_ns, Some(0.199));
    assert_eq!(clocks[0].period_ns, "20.000");
}

#[test]
fn vivado_timing_with_no_usable_clock_is_a_hard_error() {
    let err = parse_vivado_timing("no tables here at all").unwrap_err();
    assert!(err.contains("no clock"), "{err}");
}

#[test]
fn vivado_utilization_parses_the_four_resources() {
    let rpt = "\
+----------------------------+------+-------+------------+-----------+-------+
|          Site Type         | Used | Fixed | Prohibited | Available | Util% |
+----------------------------+------+-------+------------+-----------+-------+
| Slice LUTs                 | 5942 |     0 |          0 |     65200 |  9.11 |
|   LUT as Logic             | 5900 |     0 |          0 |     65200 |  9.05 |
| Slice Registers            | 1416 |     0 |          0 |    130400 |  1.09 |
| Block RAM Tile             |   16 |     0 |          0 |        75 | 21.33 |
| DSPs                       |    6 |     0 |          0 |       120 |  5.00 |
+----------------------------+------+-------+------------+-----------+-------+
";
    let u = parse_vivado_utilization(rpt).unwrap();
    assert_eq!(u["luts"]["used"], 5942);
    assert_eq!(u["luts"]["available"], 65200);
    assert_eq!(u["ffs"]["used"], 1416);
    assert_eq!(u["bram_tiles"]["used"], 16);
    assert_eq!(u["dsps"]["used"], 6);
    // the sub-row ("LUT as Logic") must not shadow the resource row
    assert_eq!(u.as_object().unwrap().len(), 4);
}

#[test]
fn vivado_utilization_missing_row_is_a_hard_error() {
    let rpt = "| Slice LUTs | 10 | 0 | 0 | 100 | 10.00 |\n";
    let err = parse_vivado_utilization(rpt).unwrap_err();
    assert!(err.contains("Slice Registers"), "{err}");
}

#[test]
fn xdc_clocks_parse_named_and_unnamed_create_clock_lines() {
    let xdc = "\
# comment: create_clock -period 1 -name nope [get_ports x]
set_property PACKAGE_PIN W5 [get_ports clk]
create_clock -period 10.000 -name clk -waveform {0.000 5.000} [get_ports clk]
create_clock -period 20.0 [get_ports {sclk}]
";
    let v = parse_xdc_clocks(xdc);
    let a = v.as_array().unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(a[0]["name"], "clk");
    assert_eq!(a[0]["period_ns"], 10.0);
    assert_eq!(a[0]["target"], "clk");
    assert_eq!(a[1]["name"], "sclk"); // unnamed: the target is the name
    assert_eq!(a[1]["period_ns"], 20.0);
}

#[test]
fn vivado_stages_parse_the_timed_lines_only() {
    let log = "\
INFO: [Common 17-349] Got license\n==> read_verilog: 0.001s\n==> synth: 11.796s\n\
some other ==> not a stage\n==> bitstream: 22.042s\n";
    let s = parse_vivado_stages(log);
    assert_eq!(s.len(), 3); // the "==>" that is not at line start is not a stage
    assert_eq!(s["synth"], 11.796);
    assert_eq!(s["bitstream"], 22.042);
    assert!(!s.contains_key("not a stage"));
}

#[test]
fn option_point_adds_yosys_flags_only_when_set_and_only_for_yosys_flows() {
    use crate::toolchain_stubs::Toolchains;
    let base = serde_json::json!({"mode": "mono"});
    assert_eq!(option_point(base.clone(), Toolchains::Opensstore, None), base);
    assert_eq!(
        option_point(base.clone(), Toolchains::Opensstore, Some("-nodsp")),
        serde_json::json!({"mode": "mono", "yosys_flags": "-nodsp"})
    );
    assert_eq!(
        option_point(serde_json::json!({}), Toolchains::Openxc7, Some("-nodsp")),
        serde_json::json!({"yosys_flags": "-nodsp"})
    );
    assert_eq!(option_point(serde_json::json!({}), Toolchains::Vivado, Some("-nodsp")), serde_json::json!({}));
}

#[test]
fn vivado_version_comes_from_the_install_path() {
    assert_eq!(
        vivado_version_in_path("/opt/v/2026.1-k7/2026.1/Vivado/bin/vivado").as_deref(),
        Some("2026.1")
    );
    assert_eq!(vivado_version_in_path("vivado"), None);
}

#[test]
fn vivado_is_found_like_the_build_finds_it() {
    let cfg = "# comment\nVIVADO_BIN := /opt/x/2025.2/Vivado/bin/vivado\n";
    // the environment wins, then config.mk, then PATH
    assert_eq!(vivado_bin(Some("/e/2026.1/Vivado/bin/vivado".into()), Some(cfg), None).as_deref(), Some("/e/2026.1/Vivado/bin/vivado"));
    assert_eq!(vivado_bin(None, Some(cfg), Some("/p/vivado".into())).as_deref(), Some("/opt/x/2025.2/Vivado/bin/vivado"));
    assert_eq!(vivado_bin(Some(String::new()), None, Some("/p/2024.2/Vivado/bin/vivado".into())).as_deref(), Some("/p/2024.2/Vivado/bin/vivado"));
    assert_eq!(vivado_bin(None, Some("VIVADO_BIN ?= /q/2025.1/Vivado/bin/vivado"), None).as_deref(), Some("/q/2025.1/Vivado/bin/vivado"));
    assert_eq!(vivado_bin(None, None, None), None);
}

#[test]
fn a_clockless_design_has_no_timing_reading_and_that_is_not_an_error() {
    let rpt = "| Design Timing Summary\n    WNS(ns) ...\n         NA  NA\n\nThere are no user specified timing constraints.\n";
    assert!(has_no_clocks(rpt));
    assert!(!has_no_clocks("no tables here at all"));
}

#[test]
fn vivado_reports_its_own_version() {
    assert_eq!(vivado_version_reported("vivado v2025.2 (64-bit)\nTool Version Limit: 2025.11\n").as_deref(), Some("2025.2"));
    assert_eq!(vivado_version_reported("vivado v2026.1 (64-bit)").as_deref(), Some("2026.1"));
    assert_eq!(vivado_version_reported("command not found"), None);
    assert_eq!(vivado_version_reported(""), None);
}

