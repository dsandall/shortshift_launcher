use super::*;
use std::path::PathBuf;

fn facts(os: Os) -> Facts {
    Facts {
        os,
        release_cpu: true,
        docker: Ok("27.0 x86_64".into()),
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
        terminal: true,
        examples_dir: PathBuf::from("/h/ss-examples"),
        examples: false,
        surfer_dir: PathBuf::from("/h/.shortshift/tools/surfer"),
    }
}

fn offer(s: Step) -> (Action, bool) {
    match s {
        Step::Offer { action, default, .. } => (action, default),
        other => panic!("expected an offer, got {other:?}"),
    }
}

fn all_extensions() -> Vec<String> {
    EXTENSIONS.iter().map(|e| e.to_lowercase()).collect()
}

// ---- options -----------------------------------------------------------------------------

#[test]
fn options_decide_with_without_yes() {
    let o = Options::new(false, vec![Item::Code], vec![Item::Examples]).unwrap();
    assert_eq!(o.decide(Item::Code, false), Answer::Yes);
    assert_eq!(o.decide(Item::Examples, true), Answer::No);
    assert_eq!(o.decide(Item::Codium, true), Answer::Ask);
    assert_eq!(o.decide(Item::Surfer, true), Answer::No, "Surfer is opt-in: never asked");
    let s = Options::new(false, vec![Item::Surfer], vec![]).unwrap();
    assert_eq!(s.decide(Item::Surfer, false), Answer::Yes, "--with surfer installs it");

    let y = Options::new(true, vec![], vec![Item::Openxc7]).unwrap();
    assert_eq!(y.decide(Item::Examples, true), Answer::Yes, "--yes takes a yes default");
    assert_eq!(y.decide(Item::Surfer, true), Answer::No, "--yes leaves opt-in items out");
    assert_eq!(y.decide(Item::Code, false), Answer::No, "--yes takes a no default");
    assert_eq!(y.decide(Item::Openxc7, true), Answer::No, "--without beats --yes");

    let yc = Options::new(true, vec![Item::Code], vec![]).unwrap();
    assert_eq!(yc.decide(Item::Code, false), Answer::Yes, "--with beats a no default");
}

#[test]
fn options_reject_an_item_in_both_lists() {
    let e = Options::new(false, vec![Item::Surfer], vec![Item::Surfer]).unwrap_err();
    assert!(e.contains("Surfer"), "{e}");
}

#[test]
fn options_parse_comma_lists() {
    use clap::Parser;
    #[derive(Parser)]
    struct T {
        #[arg(long, value_enum, value_delimiter = ',')]
        with: Vec<Item>,
    }
    let t = T::try_parse_from(["t", "--with", "toolchain,code,surfer"]).unwrap();
    assert_eq!(t.with, [Item::Openxc7, Item::Code, Item::Surfer]);
    assert_eq!(T::try_parse_from(["t", "--with", "opensstore,openxc7,vivado"]).unwrap().with,
        [Item::Opensstore, Item::Openxc7, Item::Vivado]);
}

// ---- the plan per OS ---------------------------------------------------------------------

#[test]
fn toolchain_needs_docker_and_defaults_yes() {
    let mut f = facts(Os::Debian);
    let (a, d) = offer(plan_item(Item::Openxc7, &f));
    assert_eq!(&a, &Action::Shortshift(vec!["install".into(), "openxc7".into()]));
    assert!(d);
    f.docker = Err("sudo systemctl enable --now docker".into());
    assert!(matches!(plan_item(Item::Openxc7, &f), Step::Note(_)));
    f.openxc7 = true;
    assert!(matches!(plan_item(Item::Openxc7, &f), Step::Done(_)));
}

#[test]
fn docker_is_reported_and_linux_points_at_the_installer() {
    let mut f = facts(Os::Arch);
    assert!(matches!(docker_step(&f), Step::Done(_)));
    f.docker = Err("sudo pacman -S docker".into());
    let Step::Note(n) = docker_step(&f) else { panic!() };
    assert!(n.contains("pacman") && n.contains("install.sh"), "{n}");
    let mut m = facts(Os::Macos);
    m.docker = Err("start Docker Desktop".into());
    let Step::Note(n) = docker_step(&m) else { panic!() };
    assert!(!n.contains("install.sh"), "{n}");
}

#[test]
fn code_on_debian_is_the_microsoft_deb_default_no() {
    let (a, d) = offer(plan_item(Item::Code, &facts(Os::Debian)));
    let Action::AptDeb { url } = &a else { panic!("{a:?}") };
    assert!(url.starts_with("https://code.visualstudio.com/") && url.ends_with("linux-deb-x64"), "{url}");
    assert!(!d);
    let mut arm = facts(Os::Debian);
    arm.release_cpu = false;
    let (Action::AptDeb { url }, _) = offer(plan_item(Item::Code, &arm)) else { panic!() };
    assert!(url.ends_with("linux-deb-arm64"));
}

#[test]
fn arch_editors_install_with_a_helper_and_terminal() {
    for helper in ["paru", "yay"] {
        for (item, package, default, key) in [
            (Item::Codium, "vscodium-bin", true, "vscodium"),
            (Item::Code, "visual-studio-code-bin", false, "vscode"),
        ] {
            let mut f = facts(Os::Arch);
            f.aur_helper = Some(helper.into());
            let step = plan_item(item, &f);
            let Step::Offer { question, .. } = &step else { panic!() };
            assert!(question.contains(&format!("{helper} -S {package}")));
            let (action, d) = offer(step);
            assert_eq!(action, Action::Aur { helper: helper.into(), package: package.into() });
            assert_eq!(d, default);
            assert_eq!(record_keys(&action), [key]);
            after(item, &action, &mut f);
            let (next, _) = offer(plan_item(item, &f));
            match item {
                Item::Codium => assert_eq!(next, Action::CodiumExtensions(missing_codium_extensions(&[]))),
                Item::Code => assert_eq!(next, Action::Extensions(missing_extensions(&[]))),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn arch_editors_print_without_a_helper_or_terminal() {
    for (helper, terminal) in [(None, true), (Some("paru"), false), (Some("yay"), false)] {
        for (item, package) in [(Item::Codium, "vscodium-bin"), (Item::Code, "visual-studio-code-bin")] {
            let mut f = facts(Os::Arch);
            f.aur_helper = helper.map(str::to_string);
            f.terminal = terminal;
            let (action, _) = offer(plan_item(item, &f));
            let Action::Print(s) = &action else { panic!("{action:?}") };
            assert!(s.contains(&format!("{} -S {package}", helper.unwrap_or("paru"))));
            assert!(record_keys(&action).is_empty());
            after(item, &action, &mut f);
            assert!(f.code.is_none() && f.codium.is_none());
        }
    }
}

#[test]
fn arch_codium_can_be_declined_or_excluded() {
    let mut f = facts(Os::Arch);
    f.aur_helper = Some("paru".into());
    let opts = Options::new(true, vec![], vec![Item::Codium]).unwrap();
    assert!(!take_defaults(&opts, &f).0.contains(&Item::Codium));
    let chosen = choose(&Options::default(), &f, &mut |item, _, d| item != Item::Codium && d);
    assert!(!chosen.contains(&Item::Codium));
    let (chosen, asked) = take_defaults(&Options::default(), &f);
    assert!(chosen.contains(&Item::Codium));
    assert!(!asked.iter().any(|q| q.contains("Surfer")), "Surfer is never asked: {asked:?}");
}

#[test]
fn code_on_macos_is_brew_else_the_link() {
    let mut f = facts(Os::Macos);
    f.brew = true;
    assert_eq!(offer(plan_item(Item::Code, &f)).0, Action::BrewCask("visual-studio-code".into()));
    f.brew = false;
    let (Action::Print(s), _) = offer(plan_item(Item::Code, &f)) else { panic!() };
    assert!(s.contains("code.visualstudio.com/download"));
    let (Action::Print(_), _) = offer(plan_item(Item::Code, &facts(Os::OtherLinux))) else { panic!() };
}

#[test]
fn installed_code_gets_only_the_missing_extensions() {
    let mut f = facts(Os::Arch);
    f.code = Some("/usr/bin/code".into());
    f.extensions = vec!["mshr-h.veriloghdl".into()];
    let (a, d) = offer(plan_item(Item::Code, &f));
    assert_eq!(&a, &Action::Extensions(vec!["lramseyer.vaporview".into(), "Hudson-River-Trading.vscode-slang".into(), "tamasfe.even-better-toml".into()]));
    assert!(d, "VS Code is already there: its extensions default to yes");
    f.extensions = all_extensions();
    assert!(matches!(plan_item(Item::Code, &f), Step::Done(_)));
}

#[test]
fn surfer_is_the_pinned_app_zip_even_beside_an_editor() {
    let mut f = facts(Os::Debian);
    let (a, d) = offer(plan_item(Item::Surfer, &f));
    let Action::SurferZip { url, sha256, dir } = &a else { panic!("{a:?}") };
    assert!(url.ends_with("/v0.7.0/surfer_linux_v0.7.0.zip") && url.contains("projects/42073614"));
    assert_eq!(sha256, SURFER_LINUX.1);
    assert_eq!(dir, &f.surfer_dir);
    assert!(!d, "Surfer is an extra: no by default");

    // an editor does not change it: the editor's viewer is Vaporview
    f.code = Some("/usr/bin/code".into());
    f.codium = Some("/usr/bin/codium".into());
    assert!(matches!(offer(plan_item(Item::Surfer, &f)).0, Action::SurferZip { .. }));

    let mut n = facts(Os::Arch);
    n.surfer = Some("/usr/bin/surfer".into());
    assert!(matches!(plan_item(Item::Surfer, &n), Step::Done(_)));
}

#[test]
fn surfer_on_macos_picks_the_arm_zip_and_intel_gets_cargo() {
    let mut f = facts(Os::Macos);
    let (Action::SurferZip { url, sha256, .. }, _) = offer(plan_item(Item::Surfer, &f)) else { panic!() };
    assert!(url.ends_with("surfer_macos-aarch64_v0.7.0.zip"));
    assert_eq!(sha256, SURFER_MACOS_ARM.1);
    f.release_cpu = false;
    let Step::Note(s) = plan_item(Item::Surfer, &f) else { panic!() };
    assert!(s.contains("cargo install") && s.contains("v0.7.0"), "{s}");
}

#[test]
fn wsl_leaves_code_and_surfer_to_windows() {
    let f = facts(Os::Wsl);
    assert!(matches!(plan_item(Item::Code, &f), Step::Note(n) if n.contains("shortshift.exe")));
    assert!(matches!(plan_item(Item::Surfer, &f), Step::Note(n) if n.contains("shortshift.exe")));
    assert!(matches!(plan_item(Item::Openxc7, &f), Step::Offer { .. }));
}

#[test]
fn examples_offered_once() {
    let mut f = facts(Os::Macos);
    assert_eq!(offer(plan_item(Item::Examples, &f)).0, Action::CopyExamples("/h/ss-examples".into()));
    f.examples = true;
    assert!(matches!(plan_item(Item::Examples, &f), Step::Done(_)));
}

#[test]
fn items_walk_in_setup_order() {
    assert_eq!(ITEMS, [Item::Openxc7, Item::Opensstore, Item::Vivado, Item::Code, Item::Codium, Item::Surfer, Item::Examples]);
}

#[test]
fn os_from_os_release() {
    assert_eq!(Os::from_platform("linux", "ID=ubuntu\nID_LIKE=debian\n"), Os::Debian);
    assert_eq!(Os::from_platform("linux", "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"), Os::Debian);
    assert_eq!(Os::from_platform("linux", "ID=cachyos\nID_LIKE=arch\n"), Os::Arch);
    assert_eq!(Os::from_platform("linux", "ID=fedora\n"), Os::OtherLinux);
    assert_eq!(Os::from_platform("wsl", "ID=ubuntu\n"), Os::Wsl);
    assert_eq!(Os::from_platform("macos", ""), Os::Macos);
}

/// Setup's VS Code list agrees with the shared editor definitions.
#[test]
fn extensions_match_the_shared_editor_list() {
    let mut expected = Editor::VsCode.extensions();
    expected.sort();
    let mut ours = EXTENSIONS.to_vec();
    ours.sort();
    assert_eq!(ours, expected);
}

#[test]
fn record_keys_match_the_windows_setup() {
    assert_eq!(record_keys(&Action::AptDeb { url: String::new() }), ["vscode"]);
    assert_eq!(record_keys(&Action::BrewCask("visual-studio-code".into())), ["vscode"]);
    assert!(record_keys(&Action::Extensions(EXTENSIONS.iter().map(|e| e.to_string()).collect())).is_empty());
    assert!(record_keys(&Action::Extensions(vec!["mshr-h.VerilogHDL".into()])).is_empty());
    let zip = Action::SurferZip { url: String::new(), sha256: String::new(), dir: PathBuf::new() };
    assert_eq!(record_keys(&zip), ["surfer-app"]);
    assert!(record_keys(&Action::Print("x".into())).is_empty());
    assert!(record_keys(&Action::CopyExamples(PathBuf::new())).is_empty());
}

#[test]
fn record_with_sorts_dedups_and_keeps_other_lines() {
    assert_eq!(record_with("", &["vscode"]), "vscode\n");
    assert_eq!(record_with("surfer-app\nvscode\n", &["vscode", "surfer-extension"]), "surfer-app\nsurfer-extension\nvscode\n");
    assert_eq!(record_with("future-key\n\n", &["surfer-app"]), "future-key\nsurfer-app\n");
}

#[test]
fn setup_files_live_in_the_home_state() {
    let installed = crate::ShortshiftHome { root: PathBuf::from("/h/.shortshift") };
    assert_eq!(record_path(&installed), PathBuf::from("/h/.shortshift/manager/setup-installed.txt"));
    assert_eq!(surfer_dir(&installed), PathBuf::from("/h/.shortshift/tools/surfer"));
    // a dev checkout keeps state in <checkout>/.shortshift
    let checkout = crate::testutil::scratch("setup-checkout");
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    let dev = crate::ShortshiftHome { root: checkout.clone() };
    assert_eq!(surfer_dir(&dev), checkout.join(".shortshift/tools/surfer"));
}

// ---- VSCodium ------------------------------------------------------------------------------

#[test]
fn codium_installs_per_os_and_gets_its_extensions() {
    let (a, d) = offer(plan_item(Item::Codium, &facts(Os::Debian)));
    let Action::CodiumDeb { url, sha256 } = a else { panic!("{a:?}") };
    assert!(url.ends_with(CODIUM_DEB_AMD64.0) && sha256 == CODIUM_DEB_AMD64.1);
    assert!(d, "VSCodium is the suggested editor (VS Code stays opt-in)");
    let mut arm = facts(Os::Debian);
    arm.release_cpu = false;
    assert!(matches!(offer(plan_item(Item::Codium, &arm)).0, Action::CodiumDeb { url, .. } if url.ends_with(CODIUM_DEB_ARM64.0)));
    let (Action::Print(s), _) = offer(plan_item(Item::Codium, &facts(Os::Arch))) else { panic!() };
    assert!(s.contains("vscodium-bin"));
    let mut mac = facts(Os::Macos);
    mac.brew = true;
    assert_eq!(offer(plan_item(Item::Codium, &mac)).0, Action::BrewCask("vscodium".into()));
    let (Action::Print(s), _) = offer(plan_item(Item::Codium, &facts(Os::OtherLinux))) else { panic!() };
    assert!(s.contains("com.vscodium.codium"));
    assert!(matches!(plan_item(Item::Codium, &facts(Os::Wsl)), Step::Note(_)));

    // installed: the same language extensions on Open VSX and the marketplace
    let mut f = facts(Os::Arch);
    f.codium = Some("/usr/bin/codium".into());
    let (a, d) = offer(plan_item(Item::Codium, &f));
    assert_eq!(a, Action::CodiumExtensions(vec!["lramseyer.vaporview".into(), "Hudson-River-Trading.vscode-slang".into(), "tamasfe.even-better-toml".into()]));
    assert!(d);
    f.codium_extensions = vec!["lramseyer.vaporview".into(), "hudson-river-trading.vscode-slang".into(), "tamasfe.even-better-toml".into()];
    assert!(matches!(plan_item(Item::Codium, &f), Step::Done(_)));
}

#[test]
fn surfers_extension_is_retired_for_vaporview() {
    use crate::editors::*;
    assert!(Editor::RETIRED_EXTENSIONS.contains(&SURFER_EXTENSION));
    for e in [Editor::VsCode, Editor::Codium] {
        assert!(e.extensions().contains(&VAPORVIEW_EXTENSION) && !e.extensions().contains(&SURFER_EXTENSION));
    }
}

#[test]
fn codium_is_recorded_for_uninstall() {
    assert_eq!(record_keys(&Action::CodiumDeb { url: "u".into(), sha256: "s".into() }), ["vscodium"]);
    assert_eq!(record_keys(&Action::BrewCask("vscodium".into())), ["vscodium"]);
    assert_eq!(record_keys(&Action::BrewCask("visual-studio-code".into())), ["vscode"]);
}

#[test]
fn both_editors_get_the_same_quiet_settings() {
    use crate::editors::*;
    for e in [Editor::VsCode, Editor::Codium] {
        let s = editor_settings(e, "file:///h/.shortshift/shortshift.schema.json");
        let file = settings_with("", &s).unwrap();
        for k in ["security.workspace.trust.enabled", "workbench.startupEditor", "workbench.tips.enabled",
                  "update.showReleaseNotes", "telemetry.telemetryLevel", "evenBetterToml.schema.associations"] {
            assert!(file.contains(&format!("\"{k}\"")), "{e:?} lacks {k}");
        }
        assert!(file.contains(SCHEMA_URL), "the editors point at the published schema");
        let parsed: serde_json::Value = serde_json::from_str(&file).unwrap();
        for key in ["extensions.autoUpdate", "extensions.autoCheckUpdates", "window.commandCenter",
                    "workbench.layoutControl.enabled", "editor.minimap.enabled"] {
            assert_eq!(parsed[key], false, "{key}");
        }
        for (key, value) in [("update.mode", "manual"), ("git.openRepositoryInParentFolders", "never"),
                             ("debug.showInStatusBar", "never"), ("workbench.editor.empty.hint", "hidden")] {
            assert_eq!(parsed[key], value, "{key}");
        }
        assert!(parsed.get("git.enabled").is_none());
        assert!(parsed.get("files.associations").is_none());
        assert_eq!(parsed["slang.path"], "shortshift");
        assert_eq!(parsed["slang.args"], serde_json::json!(["lsp", "slang"]));
        for extension in ["*.vcd", "*.fst", "*.ghw"] {
            assert_eq!(parsed["workbench.editorAssociations"][extension], "surfer.waveformViewer");
        }
        let theirs = r#"{"extensions.autoUpdate": true, "files.associations": {"*.xdc": "plaintext"},
                         "workbench.editorAssociations": {"*.vcd": "student.viewer"}}"#;
        let merged: serde_json::Value = serde_json::from_str(&settings_with(theirs, &s).unwrap()).unwrap();
        let original: serde_json::Value = serde_json::from_str(theirs).unwrap();
        for key in ["extensions.autoUpdate", "files.associations", "workbench.editorAssociations"] {
            assert_eq!(merged[key], original[key]);
        }
    }
}

#[test]
fn user_tasks_keep_student_labels_and_add_defaults_once() {
    use crate::editors::{EDITOR_TASKS, tasks_with};
    let fresh = tasks_with("").unwrap();
    let defaults: serde_json::Value = serde_json::from_str(EDITOR_TASKS).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&fresh).unwrap(), defaults);
    assert_eq!(tasks_with(&fresh), None);
    let theirs = r#"{"version":"2.0.0","custom":true,"tasks":[
        {"label":"my task","command":"echo mine"},
        {"label":"shortshift: build","command":"echo student build"}
    ]}"#;
    let merged = tasks_with(theirs).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&merged).unwrap();
    assert_eq!(parsed["custom"], true);
    assert_eq!(parsed["tasks"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["tasks"][0]["command"], "echo mine");
    assert_eq!(parsed["tasks"][1]["command"], "echo student build");
    assert_eq!(parsed["tasks"][2], defaults["tasks"][1]);
    assert_eq!(parsed["tasks"][3], defaults["tasks"][2]);
    assert_eq!(tasks_with(&merged), None);
}

#[test]
fn user_tasks_preserve_jsonc_and_leave_invalid_files_alone() {
    use crate::editors::tasks_with;
    for theirs in [
        "{ // header\n \"tasks\": [ /* empty */ ],\n}",
        "{\"tasks\":[{\"label\":\"mine\"}, // keep\n],}",
        "{\"tasks\":[{\"label\":\"mine\"} // keep\n]}",
        "{\"other\":\"tasks\",\"inputs\":[],\"tasks\":[]}",
        "{\"tasks\":[{\"label\":\"mine\",\"args\":[\"https://example.org/*x*/\",\"\\\"\"],}],}",
        "{\"inputs\":[] // keep\n}",
    ] {
        let merged = tasks_with(theirs).unwrap();
        if theirs.contains("// keep") { assert!(merged.contains("// keep")); }
        if theirs.contains("// header") { assert!(merged.contains("// header")); }
        assert_eq!(tasks_with(&merged), None, "{merged}");
    }
    for invalid in ["[]", "{", "{\"tasks\":{}}", "{\"tasks\":null}", "{/* unterminated", "{\"tasks\":[oops]}"] {
        assert_eq!(tasks_with(invalid), None, "{invalid}");
    }
}

// ---- asking up front ---------------------------------------------------------------------

fn take_defaults(opts: &Options, f: &Facts) -> (Vec<Item>, Vec<String>) {
    let mut asked = Vec::new();
    let chosen = choose(opts, f, &mut |_, q, d| {
        asked.push(q.to_string());
        d
    });
    (chosen, asked)
}

#[test]
fn defaults_match_the_windows_options_card() {
    // Windows: toolchain yes, VSCodium the editor, Surfer unticked; setup also copies the examples
    let (chosen, asked) = take_defaults(&Options::default(), &facts(Os::Debian));
    assert_eq!(chosen, [Item::Openxc7, Item::Codium, Item::Examples]);
    assert_eq!(asked.len(), 5, "every question is asked once, Surfer's never: {asked:?}");
}

#[test]
fn with_surfer_installs_the_app_without_asking() {
    let o = Options::new(false, vec![Item::Surfer], vec![]).unwrap();
    let mut asked = Vec::new();
    let chosen = choose(&o, &facts(Os::Arch), &mut |_, q, d| {
        asked.push(q.to_string());
        d
    });
    assert!(chosen.contains(&Item::Surfer));
    assert!(!asked.iter().any(|q| q.contains("Surfer")), "{asked:?}");
}

#[test]
fn decide_assumes_the_installer_sets_up_docker() {
    let mut f = facts(Os::Debian);
    f.docker = Err("install Docker".into());
    let plain = take_defaults(&Options::default(), &f).0;
    assert!(!plain.contains(&Item::Openxc7), "no Docker, no toolchain question");
    let opts = Options { decide: true, ..Options::default() };
    assert!(take_defaults(&opts, &f).0.contains(&Item::Openxc7));
}

#[test]
fn decide_line_names_every_item_once() {
    let line = decide_line(&[Item::Openxc7, Item::Codium, Item::Surfer, Item::Examples]);
    assert_eq!(line, "--with openxc7,codium,surfer,examples --without opensstore,vivado,code");
    assert_eq!(decide_line(&[]), "--without openxc7,opensstore,vivado,code,codium,surfer,examples");
    // and setup reads it back
    let o = Options::new(
        false,
        vec![Item::Openxc7, Item::Codium, Item::Surfer, Item::Examples],
        vec![Item::Opensstore, Item::Code],
    )
    .unwrap();
    let (chosen, asked) = take_defaults(&o, &facts(Os::Debian));
    assert!(asked.is_empty(), "nothing left to ask: {asked:?}");
    assert_eq!(chosen, [Item::Openxc7, Item::Codium, Item::Surfer, Item::Examples]);
}

#[test]
fn done_items_are_not_asked() {
    let mut f = facts(Os::Debian);
    f.openxc7 = true;
    f.examples = true;
    let (chosen, asked) = take_defaults(&Options::default(), &f);
    assert!(!chosen.contains(&Item::Openxc7) && !chosen.contains(&Item::Examples));
    assert_eq!(asked.len(), 3);
}

#[test]
fn answers_parse_with_enter_as_the_default() {
    assert!(parse_answer("\n", true));
    assert!(!parse_answer("\n", false));
    assert!(parse_answer("y\n", false) && parse_answer("Yes", false));
    assert!(!parse_answer("n\n", true) && !parse_answer("No", true));
}

#[test]
fn codium_hides_run_and_debug_and_accounts_in_its_window_state() {
    use crate::editors::*;
    // a fresh install has no list yet: Run and Debug is added unpinned
    let v: serde_json::Value = serde_json::from_str(&pinned_without_debug(None)).unwrap();
    assert_eq!(v[0]["id"], "workbench.view.debug");
    assert_eq!(v[0]["pinned"], false);
    // an existing list keeps its other entries and only unpins Run and Debug
    let old = r#"[{"id":"workbench.view.explorer","pinned":true,"visible":false,"order":0},{"id":"workbench.view.debug","pinned":true,"visible":false,"order":3}]"#;
    let v: serde_json::Value = serde_json::from_str(&pinned_without_debug(Some(old))).unwrap();
    assert_eq!(v[0]["pinned"], true);
    assert_eq!(v[1]["pinned"], false);
    // and the database itself: created when absent, both keys written
    let d = crate::testutil::scratch("codium-state");
    hide_activity_items(&d).unwrap();
    let db = rusqlite::Connection::open(d.join("globalStorage/state.vscdb")).unwrap();
    let get = |k: &str| db.query_row("SELECT value FROM ItemTable WHERE key = ?1", [k], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(get("workbench.activity.showAccounts"), "false");
    assert!(get("workbench.activity.pinnedViewlets2").contains("\"pinned\":false"));
    hide_activity_items(&d).unwrap(); // running it again changes nothing else
}


#[test]
fn copied_examples_pin_the_schema_to_this_version() {
    use crate::editors::{pin_schema, SCHEMA_LATEST, SCHEMA_URL};
    assert!(SCHEMA_URL.ends_with(&format!("/schema/{}.json", env!("CARGO_PKG_VERSION"))));
    let toml = format!("#:schema {SCHEMA_LATEST}\n[design]\n");
    let pinned = String::from_utf8(pin_schema("examples/rca/shortshift.toml", toml.as_bytes())).unwrap();
    assert_eq!(pinned, format!("#:schema {SCHEMA_URL}\n[design]\n"));
    // other files, and tomls without the line, are untouched
    assert_eq!(pin_schema("examples/rca/rca.v", toml.as_bytes()), toml.as_bytes());
    assert_eq!(pin_schema("examples/x/shortshift.toml", b"[design]\n"), b"[design]\n");
    // the repository's examples name the latest schema, so a release never edits them
    for f in ["rca", "riscv-hazard3", "riscv-otter"] {
        let t = std::fs::read_to_string(format!("{}/../../examples/{f}/shortshift.toml", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(t.starts_with(&format!("#:schema {SCHEMA_LATEST}")), "{f}");
    }
}
