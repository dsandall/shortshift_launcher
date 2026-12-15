use super::*;
use clap::Parser;

#[derive(Parser)]
struct Flags {
    #[arg(long, short = 'y')]
    yes: bool,
    #[arg(long, value_enum, value_delimiter = ',')]
    with: Vec<Item>,
    #[arg(long, value_enum, value_delimiter = ',')]
    without: Vec<Item>,
}

fn options(line: &str) -> Result<Options, String> {
    let flags = Flags::try_parse_from(std::iter::once("setup").chain(line.split_whitespace()))
        .map_err(|e| e.to_string())?;
    Options::new(flags.yes, flags.with, flags.without)
}

fn facts() -> Facts {
    Facts {
        os: Os::Debian,
        release_cpu: true,
        docker: Ok("mock Docker".into()),
        openxc7: false,
        opensstore: false,
        vivado: None,
        code: None,
        extensions: vec![],
        codium: None,
        codium_extensions: vec![],
        surfer: None,
        brew: false,
        aur_helper: None,
        terminal: false,
        examples_dir: PathBuf::from("examples"),
        examples: false,
        surfer_dir: PathBuf::from("surfer"),
    }
}

#[test]
fn aliases_normalize_before_conflict_detection() {
    assert_eq!(
        options("--with toolchain,openxc7").unwrap().with,
        [Item::Openxc7]
    );
    assert!(
        options("--with toolchain --without openxc7")
            .unwrap_err()
            .contains("both")
    );
    assert!(options("--with openxc7 --without toolchain").is_err());
    let o = options("--yes --without toolchain --with opensstore,vivado,code,codium").unwrap();
    let p = selection_plan(&o, &facts(), &mut |_, _, _| {
        panic!("explicit flags must not prompt")
    });
    assert!(!p.requested.contains(&Item::Openxc7));
    for item in [Item::Opensstore, Item::Code, Item::Codium] {
        assert!(p.requested.contains(&item));
    }
}

#[test]
fn fresh_linux_noninteractive_defaults_are_unchanged() {
    let mut prompt = Prompt {
        tty: None,
        stdin: false,
        to_stderr: true,
    };
    let p = selection_plan(&Options::default(), &facts(), &mut |_, q, d| {
        prompt.ask(q, d)
    });
    assert_eq!(p.requested, [Item::Openxc7, Item::Codium, Item::Examples]);
    assert_eq!(p.pending, p.requested);
    assert_eq!(
        decide_line(&p.requested),
        "--with openxc7,codium,examples --without opensstore,vivado,code,surfer"
    );
    let yes = selection_plan(&options("--yes").unwrap(), &facts(), &mut |_, _, _| {
        panic!("--yes prompts")
    });
    assert_eq!(p, yes);
    // Also pin the unchanged execution planner while the new model is staged.
    assert_eq!(
        choose(
            &options("--yes").unwrap(),
            &facts(),
            &mut |_, _, _| panic!()
        ),
        p.pending
    );
}

#[test]
fn completed_or_blocked_choices_survive_without_becoming_pending_actions() {
    let mut f = facts();
    f.openxc7 = true;
    f.examples = true;
    f.codium = Some(PathBuf::from("codium"));
    f.codium_extensions = Editor::Codium
        .extensions()
        .iter()
        .map(|e| e.to_lowercase())
        .collect();
    let p = selection_plan(&options("--yes").unwrap(), &f, &mut |_, _, _| panic!());
    assert_eq!(p.requested, [Item::Openxc7, Item::Codium, Item::Examples]);
    assert!(p.pending.is_empty());
    let replay = selection_plan(
        &options(&decide_line(&p.requested)).unwrap(),
        &f,
        &mut |_, _, _| panic!(),
    );
    assert_eq!(replay, p);
    f.openxc7 = false;
    f.docker = Err("Docker unavailable until installer sets it up".into());
    let blocked = selection_plan(
        &options("--yes --with openxc7,vivado").unwrap(),
        &f,
        &mut |_, _, _| panic!(),
    );
    assert!(blocked.requested.contains(&Item::Openxc7));
    assert!(!blocked.requested.contains(&Item::Opensstore));
    assert!(!blocked.requested.contains(&Item::Vivado), "a flag cannot make Vivado detected");
    assert!(
        blocked.pending.is_empty(),
        "no new toolchain execution wiring in this stage"
    );
}

#[test]
fn every_choice_is_explicit_and_round_trips_without_questions() {
    // All seven items, including extras: stronger than just the 32 editor/toolchain sets.
    for mask in 0..(1 << ITEMS.len()) {
        let requested = ITEMS
            .into_iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, item)| item)
            .collect::<Vec<_>>();
        let line = decide_line(&requested);
        let o = options(&line).unwrap();
        assert_eq!(o.with.len() + o.without.len(), ITEMS.len());
        for item in ITEMS {
            assert_ne!(o.with.contains(&item), o.without.contains(&item));
        }
        let replay = selection_plan(&o, &facts(), &mut |_, _, _| {
            panic!("replay prompted: {line}")
        });
        let expected: Vec<_> = requested.into_iter().filter(|i| *i != Item::Vivado).collect();
        assert_eq!(replay.requested, expected);
    }
}

#[test]
fn vivado_is_read_only_and_never_schedules_downloads_or_installation() {
    for present in [false, true] {
        let mut f = facts();
        f.vivado = present.then(|| crate::vivado_discovery::Detected {
            version: "2025.2".into(), path: PathBuf::from("/tools/Xilinx/Vivado/2025.2/bin/vivado"),
            usable_from_builds: true,
        });
        for flag in ["--with vivado", "--without vivado", ""] {
            let o = options(&format!("--yes --without toolchain,openxc7,code,codium,surfer,examples {flag}")).unwrap();
            let p = selection_plan(&o, &f, &mut |_, _, _| panic!("Vivado must never prompt"));
            assert_eq!(p.requested.contains(&Item::Vivado), present);
            assert!(p.pending.is_empty(), "zero install/download actions");
            assert!(choose(&o, &f, &mut |_, _, _| panic!()).is_empty());
            let step = plan_item(Item::Vivado, &f);
            if present {
                assert_eq!(step, Step::Done("detected 2025.2 (not installed by shortshift)".into()));
            } else {
                assert_eq!(step, Step::Note("not found · get it from AMD".into()));
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn install_sh_replays_decide_flags_and_keeps_its_failure_fallback() {
    use std::os::unix::fs::PermissionsExt;
    use std::{fs, process::Command};
    let dir = crate::testutil::scratch("setup-decide-replay");
    // Execute the actual question/replay block, not a rewritten shell equivalent.
    // Bootstrap/downloads and Docker are outside this test; the launcher is mocked.
    let installer = include_str!("../../../../packaging/install.sh");
    let block = installer
        .split("# ---- every question first, then the downloads")
        .nth(1)
        .unwrap();
    let block = block.split_once('\n').unwrap().1;
    let block = block
        .split("\necho\nif [ -n \"$wsl_desktop\"")
        .next()
        .unwrap();
    let bin = dir.join("bin with spaces");
    fs::create_dir_all(&bin).unwrap();
    let launcher = bin.join("shortshift");
    fs::write(
        &launcher,
        r#"#!/bin/sh
if [ "$*" = 'setup --decide' ]; then
    [ "${FAIL_DECIDE:-0}" = 0 ] || exit 1
    printf '%s\n' "$DECIDE_LINE"
else
    printf '%s\n' "$@" > "$REPLAY_LOG"
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!("set -eu\nos=Linux\nrelogin=''\nstep() {{ :; }}\n{block}");
    let log = dir.join("replay");
    for (line, fail) in [
        (
            decide_line(&[Item::Openxc7, Item::Codium, Item::Examples]),
            false,
        ),
        (decide_line(&ITEMS), false),
        (decide_line(&[]), false),
        (
            decide_line(&[Item::Opensstore, Item::Vivado, Item::Code, Item::Codium]),
            false,
        ),
        (String::new(), true),
    ] {
        let out = Command::new("sh")
            .args(["-c", &script])
            .env("BIN_DIR", &bin)
            .env("SHORTSHIFT_NO_DOCKER", "1")
            .env("DECIDE_LINE", &line)
            .env("FAIL_DECIDE", if fail { "1" } else { "0" })
            .env("REPLAY_LOG", &log)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let actual = fs::read_to_string(&log).unwrap();
        let expected = if fail { "--yes" } else { &line };
        assert_eq!(
            actual.lines().collect::<Vec<_>>(),
            std::iter::once("setup")
                .chain(expected.split_whitespace())
                .collect::<Vec<_>>()
        );
        let p = selection_plan(&options(expected).unwrap(), &facts(), &mut |_, _, _| {
            panic!("shell replay prompted")
        });
        if fail {
            let picked = p.requested.iter().filter(|i| {
                matches!(
                    i,
                    Item::Openxc7 | Item::Opensstore | Item::Vivado | Item::Code | Item::Codium
                )
            });
            assert_eq!(picked.collect::<Vec<_>>(), [&Item::Openxc7, &Item::Codium]);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}
