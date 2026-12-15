use super::*;

fn decl(text: &str) -> SimDecl {
    DesignDecl::parse_sim(text, "t").unwrap().unwrap()
}

const TOML: &str = "[design]\ntop = \"rca_top\"\nsources = [\"rca.v\"]\n[sim]\ntop = \"tb_rca\"\nsources = [\"tb_rca.v\"]\n";

#[test]
fn iverilog_compiles_the_testbench_with_the_design_then_runs_it() {
    let s = decl(TOML);
    let d = DesignDecl::parse(TOML, "t").unwrap();
    let c = commands(&s, &d.sources).unwrap();
    assert_eq!(c[0], ["iverilog", "-g2012", "-s", "tb_rca", "-o", "build/sim_tb_rca", "tb_rca.v", "rca.v"]);
    assert_eq!(c[1], ["vvp", "-n", "build/sim_tb_rca"]);
}

#[test]
fn verilator_and_flags_are_honoured_and_sources_not_repeated() {
    let s = decl("[design]\ntop = \"t\"\nsources = [\"a.v\"]\n[sim]\ntop = \"tb\"\nsources = [\"tb.v\", \"a.v\"]\ntool = \"verilator\"\nflags = [\"-DX\"]\n");
    let c = commands(&s, &["a.v".to_string()]).unwrap();
    assert_eq!(c[0].iter().filter(|a| *a == "a.v").count(), 1);
    assert!(c[0].contains(&"-DX".to_string()) && c[0].contains(&"--top-module".to_string()));
    assert_eq!(c[1], ["build/sim_obj/Vsim"]);
}

#[test]
fn an_unknown_tool_or_key_is_an_error() {
    let s = decl("[design]\ntop = \"t\"\nsources = [\"a.v\"]\n[sim]\ntop = \"tb\"\ntool = \"modelsim\"\n");
    assert!(commands(&s, &[]).is_err());
    assert!(DesignDecl::parse_sim("[sim]\ntop = \"tb\"\ntopp = 1\n", "t").is_err());
}

#[test]
fn no_sim_block_is_none() {
    assert!(DesignDecl::parse_sim("[design]\ntop = \"t\"\nsources = [\"a.v\"]\n", "t").unwrap().is_none());
}
