use super::*;

fn project(files: &[(&str, &str)]) -> std::path::PathBuf {
    // one folder per test: the tests run in parallel
    let name = std::thread::current().name().unwrap_or("x").replace("::", "-");
    let d = crate::testutil::scratch(&format!("sources-{name}"));
    for (f, text) in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

#[test]
fn globs_and_folders_expand_once_in_order() {
    let d = project(&[("top.sv", ""), ("rtl/a.sv", ""), ("rtl/b.v", ""), ("rtl/sub/c.sv", ""), ("rtl/inc.svh", ""),
                      ("rtl/notes.txt", ""), ("build/gen.sv", ""), ("tb/tb_top.sv", "")]);
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(expand(&d, &s(&["top.sv", "rtl/"])).unwrap(), ["top.sv", "rtl/a.sv", "rtl/b.v", "rtl/sub/c.sv"], "a folder brings .v/.sv, not headers, text or build/");
    assert_eq!(expand(&d, &s(&["rtl/*.sv"])).unwrap(), ["rtl/a.sv"]);
    assert_eq!(expand(&d, &s(&["rtl/**/*.sv"])).unwrap(), ["rtl/a.sv", "rtl/sub/c.sv"]);
    assert_eq!(expand(&d, &s(&["rtl/b.v", "rtl/*.v"])).unwrap(), ["rtl/b.v"], "named once even when a glob matches it again");
    assert_eq!(expand(&d, &s(&["made_by_prepare.sv"])).unwrap(), ["made_by_prepare.sv"], "plain names pass through");
    assert!(expand(&d, &s(&["rtl/*.vhd"])).unwrap_err().contains("matches no files"));
    assert!(expand(&d, &s(&["tb/../nothing/"])).is_err());
}

#[test]
fn packages_come_before_their_users() {
    let d = project(&[
        ("core.sv", "import cpu_pkg::*;\nmodule core; opcode_t op; endmodule"),
        ("alu.sv", "module alu; cpu_pkg::opcode_t o; // uses types_pkg:: only in a comment\nendmodule"),
        ("cpu_pkg.sv", "package cpu_pkg; import types_pkg::*; typedef logic [6:0] opcode_t; endpackage"),
        ("types_pkg.sv", "package types_pkg; endpackage"),
        ("top.sv", "module top; core c(); alu a(); endmodule"),
    ]);
    let files: Vec<String> = ["core.sv", "alu.sv", "cpu_pkg.sv", "types_pkg.sv", "top.sv"].iter().map(|s| s.to_string()).collect();
    assert_eq!(order(&d, files).unwrap(), ["types_pkg.sv", "cpu_pkg.sv", "core.sv", "alu.sv", "top.sv"]);
}

#[test]
fn package_references_ignore_comments_strings_and_macros() {
    let (defs, uses) = package_refs("// import a_pkg::*;\n/* b_pkg::x */ package mine; string s = \"c_pkg::y\"; `M::z import d_pkg::*; endpackage");
    assert_eq!(defs.into_iter().collect::<Vec<_>>(), ["mine"]);
    assert_eq!(uses.into_iter().collect::<Vec<_>>(), ["d_pkg"]);
}

#[test]
fn a_package_cycle_is_named() {
    let d = project(&[("a.sv", "package a; import b::*; endpackage"), ("b.sv", "package b; import a::*; endpackage")]);
    let e = order(&d, vec!["a.sv".into(), "b.sv".into()]).unwrap_err();
    assert!(e.contains("cycle") && e.contains("a.sv") && e.contains("b.sv"), "{e}");
}
