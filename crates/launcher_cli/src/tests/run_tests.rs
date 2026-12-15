use super::*;

#[test]
fn argv_mounts_parent_and_runs_in_project() {
    let a = argv(
        Path::new("/w/proj"),
        "sha256:x",
        &["iverilog".into(), "-g2012".into(), "a.v".into()],
        Some("1:2"),
        Stdin::None,
    )
    .unwrap();
    assert_eq!(
        a.join(" "),
        "run --rm -u 1:2 -e HOME=/tmp -v /w:/w -w /w/proj --entrypoint iverilog sha256:x -g2012 a.v"
    );
}

#[test]
fn lsp_transport_preserves_paths_with_spaces_and_never_uses_a_tty() {
    let a = argv(Path::new("/work/student projects/rca"), "image",
        &["slang-server".into()], Some("1000:1000"), Stdin::Pipe).unwrap();
    assert!(a.contains(&"-i".into()));
    assert!(!a.contains(&"-t".into()));
    let mount = a.iter().position(|s| s == "-v").unwrap();
    assert_eq!(a[mount + 1], "/work/student projects:/work/student projects");
    let cwd = a.iter().position(|s| s == "-w").unwrap();
    assert_eq!(a[cwd + 1], "/work/student projects/rca");
    assert!(a.ends_with(&["--entrypoint".into(), "slang-server".into(), "image".into()]));
}

#[test]
fn empty_command_and_root_project_refuse() {
    assert!(argv(Path::new("/w/p"), "i", &[], None, Stdin::None).is_err());
    assert!(argv(Path::new("/p"), "i", &["ls".into()], None, Stdin::None).is_err());
}

#[test]
fn stdin_modes_map_to_docker_flags() {
    let f = |m| argv(Path::new("/w/p"), "i", &["ls".into()], None, m).unwrap().join(" ");
    assert!(f(Stdin::None).starts_with("run --rm -e"));
    assert!(f(Stdin::Pipe).starts_with("run --rm -i -e"));
    assert!(f(Stdin::Tty).starts_with("run --rm -i -t -e"));
}

#[test]
fn a_project_gives_slang_its_filelist_with_the_testbench_on_top() {
    let p = crate::testutil::scratch("slang-filelist");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("a.v"), "module a; endmodule").unwrap();
    std::fs::write(p.join("tb.v"), "module tb; a u(); endmodule").unwrap();
    std::fs::write(p.join("shortshift.toml"), "[design]\ntop = \"a\"\nsources = [\"a.v\"]\nxdc = \"x.xdc\"\n[sim]\ntop = \"tb\"\nsources = [\"tb.v\"]\n").unwrap();
    let fl = slang_filelist(&p).unwrap().unwrap();
    assert_eq!(fl, "--top tb\n--timescale 1ns/1ps\na.v\ntb.v\n");
    assert!(slang_filelist(&p.join("nowhere")).unwrap().is_none());
}

