use super::*;
use clap::CommandFactory;

/// The hand-written grouped list names every visible subcommand, and only real ones.
#[test]
fn grouped_help_lists_every_visible_command() {
    // the text a reader sees: HELP without its colour codes
    let plain = { let mut s = String::new(); let mut esc = false; for ch in HELP.chars() { if ch == '\x1b' { esc = true } else if esc { esc = ch != 'm' } else { s.push(ch) } } s };
    let cmd = Cli::command();
    let visible: Vec<String> =
        cmd.get_subcommands().filter(|c| !c.is_hide_set()).map(|c| c.get_name().to_string()).collect();
    for name in &visible {
        assert!(
            plain.lines().any(|l| l.trim_start().starts_with(&format!("{name} ")) || l.contains(&format!(" {name}"))),
            "`{name}` is missing from HELP"
        );
    }
    for l in plain.lines().filter(|l| l.starts_with("  ") && !l.contains("shortshift")) {
        let name = l.split_whitespace().next().unwrap();
        assert!(visible.iter().any(|v| v == name), "HELP lists `{name}`, which is not a command");
    }
}

#[test]
fn short_descriptions_fit_one_line() {
    for c in Cli::command().get_subcommands().filter(|c| !c.is_hide_set()) {
        let about = c.get_about().map(|a| a.to_string()).unwrap_or_default();
        assert!(about.len() <= 60 && !about.contains('\n'), "`{}` about is too long: {about}", c.get_name());
    }
}

#[test]
fn build_and_sim_accept_verbose() {
    for flag in ["-v", "--verbose"] {
        assert!(matches!(Cli::try_parse_from(["shortshift", "build", flag]).unwrap().command, Some(Cmd::Build { verbose: true, .. })));
        assert!(matches!(Cli::try_parse_from(["shortshift", "sim", flag]).unwrap().command, Some(Cmd::Sim { verbose: true, .. })));
    }
    assert!(matches!(Cli::try_parse_from(["shortshift", "sim"]).unwrap().command, Some(Cmd::Sim { verbose: false, .. })));
}

#[test]
fn completion_scripts_cover_commands_and_windows_alias() {
    for name in ["bash", "zsh", "fish", "powershell"] {
        let cli = Cli::try_parse_from(["shortshift", "completions", name]).unwrap();
        let Some(Cmd::Completions { shell }) = cli.command else { panic!() };
        let mut bytes = Vec::new();
        completions(shell, &mut bytes);
        let script = String::from_utf8(bytes).unwrap();
        assert!(script.contains("shortshift"));
        assert!(script.contains("build") && script.contains("verbose"));
        assert!(!script.contains('\x1b'));
        if name == "powershell" {
            assert!(script.contains("-CommandName 'shortshift'"));
            assert!(script.contains("-CommandName 'ss'"));
        }
    }
    assert!(Cli::try_parse_from(["shortshift", "completions", "elvish"]).is_err());
}

#[test]
fn setup_parses_with_without_and_yes() {
    use shortshift::setup::Item;
    let cli = Cli::try_parse_from(["shortshift", "setup", "--yes", "--with", "code,surfer", "--without", "examples"]).unwrap();
    let Some(Cmd::Setup { yes, with, without, .. }) = cli.command else { panic!("not setup") };
    assert!(yes);
    assert_eq!(with, [Item::Code, Item::Surfer]);
    assert_eq!(without, [Item::Examples]);
    assert!(Cli::try_parse_from(["shortshift", "setup", "--with", "docker"]).is_err(), "docker is not a setup item");
    let Some(Cmd::Setup { yes, with, without, .. }) = Cli::try_parse_from(["shortshift", "setup", "-y"]).unwrap().command else {
        panic!()
    };
    assert!(yes && with.is_empty() && without.is_empty());
}

#[test]
fn setup_accepts_independent_choices_and_legacy_toolchain_alias() {
    use shortshift::setup::{Item, Options};
    let Some(Cmd::Setup { yes, with, without, decide }) = Cli::try_parse_from([
        "shortshift", "setup", "--decide", "--yes",
        "--with", "codium,code,opensstore,vivado", "--without", "toolchain",
    ]).unwrap().command else { panic!("not setup") };
    assert!(yes && decide);
    assert_eq!(with, [Item::Codium, Item::Code, Item::Opensstore, Item::Vivado]);
    assert_eq!(without, [Item::Openxc7]);
    assert!(Options::new(yes, with, without).is_ok());
    let Some(Cmd::Setup { yes, with, without, .. }) = Cli::try_parse_from([
        "shortshift", "setup", "--with", "toolchain", "--without", "openxc7",
    ]).unwrap().command else { panic!("not setup") };
    assert!(Options::new(yes, with, without).is_err());
}

#[test]
fn fish_completion_offers_the_view_kinds() {
    let mut out = Vec::new();
    super::completions(super::CompletionShell::Fish, &mut out);
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("__fish_shortshift_using_subcommand view\" -f -a \"schematic synth blocks fsm deps\""), "{s}");
}

