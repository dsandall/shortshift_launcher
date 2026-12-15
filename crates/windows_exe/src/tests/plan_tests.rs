use super::*;

#[test]
fn fresh_install_defaults_to_openxc7() {
    let c = Choices::default();
    assert_eq!(c, Choices { usbipd: true, opensstore: false, openxc7: true, codium: true, vscode: false, surfer: false });
    assert_eq!(c.editors(), [Editor::Codium]);
    assert_eq!(c.toolchains(), ["openxc7"]);
}

#[test]
fn every_mix_of_editors_and_toolchains_round_trips() {
    for bits in 0..64u8 {
        let b = |i: u8| bits & (1 << i) != 0;
        let c = Choices { usbipd: b(0), opensstore: b(1), openxc7: b(2), codium: b(3), vscode: b(4), surfer: b(5) };
        assert_eq!(Choices::parse(&c.format()), c, "{bits:06b}");
    }
    // both editors, both toolchains, none of either
    let both = Choices { codium: true, vscode: true, opensstore: true, openxc7: true, ..Choices::default() };
    assert_eq!(both.editors(), [Editor::Codium, Editor::VsCode]);
    assert_eq!(both.toolchains(), ["openxc7", "opensstore"]);
    let none = Choices { codium: false, vscode: false, opensstore: false, openxc7: false, ..Choices::default() };
    assert!(none.editors().is_empty() && none.toolchains().is_empty());
    assert!(!none.tasks().contains(&Task::Editor));
    // openxc7 alone: it is the default toolchain (first in order)
    let x = Choices { opensstore: false, openxc7: true, ..Choices::default() };
    assert_eq!(x.toolchains(), ["openxc7"]);
}

#[test]
fn older_choice_files_keep_their_meaning() {
    // one editor (`editor=`), the setups before independent editors
    assert_eq!(Choices::parse("editor=vscode\n").editors(), [Editor::VsCode]);
    assert_eq!(Choices::parse("editor=codium\n").editors(), [Editor::Codium]);
    assert!(Choices::parse("editor=no\n").editors().is_empty());
    // 0.1.x: `vscode=yes` alone meant VS Code instead of VSCodium; `toolchain` is opensstore
    let old = Choices::parse("vscode=yes\r\ntoolchain=no\nusbipd=no\nsurfer=yes\n");
    assert_eq!(old.editors(), [Editor::VsCode]);
    assert!(old.toolchains().is_empty());
    assert!(!old.usbipd && old.surfer);
    // a resume after the restart reads back exactly what was ticked
    let ticked = Choices { codium: true, vscode: true, openxc7: true, ..Choices::default() };
    assert_eq!(Choices::parse(&ticked.format()), ticked);
}

#[test]
fn the_vivado_row_reports_and_never_offers_an_install() {
    let (on, text) = vivado_row(Some("2025.2"));
    assert!(on);
    assert!(text.contains("detected 2025.2") && text.contains("not installed by shortshift"), "{text}");
    assert!(text.contains("support coming"), "Windows Vivado is not usable from WSL builds yet: {text}");
    let (on, text) = vivado_row(None);
    assert!(!on);
    assert_eq!(text, "not found ·");
}

#[test]
fn the_command_then_wsl_come_first_and_the_core_runs_in_line() {
    let t = Choices::default().tasks();
    // the Programs copy (what RunOnce resumes) exists before WSL may ask for a restart
    assert_eq!(&t[..2], [Task::Command, Task::Wsl]);
    let core: Vec<Task> = t.iter().copied().filter(|t| t.gates_ready()).collect();
    assert_eq!(
        core,
        [Task::Command, Task::Wsl, Task::Distro, Task::User, Task::Launcher, Task::Docker, Task::Toolchain]
    );
}

#[test]
fn only_the_core_gates_ready() {
    for t in Task::ALL {
        assert_eq!(t.gates_ready(), !matches!(t, Task::Usbipd | Task::Editor | Task::Surfer), "{t:?}");
    }
    let c = Choices { codium: false, vscode: true, ..Choices::default() };
    assert!(!c.surfer, "Surfer is an extra, unticked by default");
    let mut rows: Vec<(Task, State)> = c.tasks().into_iter().map(|t| (t, State::Pending)).collect();
    assert!(!ready(&rows));
    for (t, s) in rows.iter_mut() {
        if t.gates_ready() {
            *s = State::Done;
        }
    }
    // the extras still running do not hold back ready, but they are named
    assert!(ready(&rows));
    assert_eq!(still_running(&rows), [Task::Usbipd, Task::Editor]);
    // a skipped toolchain (unticked, or its download failed) still lets the window finish
    rows[6].1 = State::Skipped;
    assert!(ready(&rows));
    // a failed core task never reads as ready
    rows[2].1 = State::Failed;
    assert!(!ready(&rows));
    // finished extras, failed or not, are no longer running
    for (t, s) in rows.iter_mut() {
        if !t.gates_ready() {
            *s = if *t == Task::Editor { State::Failed } else { State::Done };
        }
    }
    assert!(still_running(&rows).is_empty());
}

#[test]
fn extras_wait_only_where_they_must() {
    let with_code = Choices { codium: false, vscode: true, ..Choices::default() };
    let without = Choices { codium: false, vscode: false, ..Choices::default() };
    // one MSI install at a time: usbipd-win's waits for WSL's
    assert_eq!(Task::Usbipd.waits_for(&without), Some(Task::Wsl));
    // Surfer is its own app: it waits for nothing
    assert_eq!(Task::Surfer.waits_for(&with_code), None);
    assert_eq!(Task::Editor.waits_for(&with_code), None);
    // nothing in the core waits on an extra
    for t in Task::ALL.into_iter().filter(|t| t.gates_ready()) {
        assert!(t.waits_for(&with_code).is_none_or(|w| w.gates_ready()), "{t:?}");
    }
}

#[test]
fn rows_follow_the_choices() {
    let none = Choices { usbipd: false, opensstore: false, openxc7: false, codium: false, vscode: false, surfer: false };
    assert!(none.tasks().iter().all(|t| t.gates_ready()));
    assert!(none.tasks().contains(&Task::Toolchain)); // unticked, it shows as skipped
    let all = Choices { usbipd: true, opensstore: true, openxc7: false, codium: false, vscode: true, surfer: true };
    assert_eq!(all.tasks(), Task::ALL);
}

#[test]
fn every_download_starts_at_once_on_a_fresh_pc() {
    let all = Choices { usbipd: true, opensstore: true, openxc7: true, codium: false, vscode: true, surfer: true };
    let f = fetches(&all, &Have::default(), 3);
    assert_eq!(
        f,
        [Fetch::UsbipdMsi, Fetch::Editor(Editor::VsCode), Fetch::SurferZip, Fetch::Rootfs, Fetch::Image(0), Fetch::Image(1), Fetch::Image(2)]
    );
}

#[test]
fn nothing_is_downloaded_twice_or_needlessly() {
    let all = Choices { usbipd: true, opensstore: true, openxc7: true, codium: false, vscode: true, surfer: true };
    let have = Have { usbipd: true, vscode: true, distro: true, ..Have::default() };
    assert!(fetches(&Choices { surfer: false, ..all }, &have, 3).is_empty());
    // Surfer unticked (the default): no zip
    assert!(!fetches(&Choices { surfer: false, ..all }, &Have::default(), 3).contains(&Fetch::SurferZip));
    // offline files beside the exe replace the downloads
    let h = Have { rootfs_beside: true, images_beside: true, ..Have::default() };
    let f = fetches(&all, &h, 3);
    assert!(!f.contains(&Fetch::Rootfs) && !f.contains(&Fetch::Image(0)));
    // no toolchain chosen: no image files
    let no_tc = Choices { opensstore: false, openxc7: false, ..all };
    assert!(!fetches(&no_tc, &Have::default(), 3).iter().any(|f| matches!(f, Fetch::Image(_))));
}

#[test]
fn choices_round_trip_and_default() {
    let c = Choices { usbipd: false, opensstore: true, openxc7: false, codium: false, vscode: true, surfer: false };
    assert_eq!(Choices::parse(&c.format()), c);
    assert_eq!(Choices::parse(""), Choices::default());
    assert_eq!(Choices::parse("vscode=yes\r\nbogus\nsurfer=maybe\n"), Choices { codium: false, vscode: true, ..Choices::default() });
}

#[test]
fn the_default_tarballs_come_from_the_pins() {
    let toml = include_str!("../../../../modules/images.toml");
    let t = default_tarballs(toml);
    let files: Vec<&str> = t.iter().map(|t| t.file.as_str()).collect();
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(files[0].starts_with("shortshift-base-"));
    assert!(files.iter().any(|f| f.starts_with("shortshift-openxc7-hb-")));
    assert!(files.iter().any(|f| f.starts_with("shortshift-chipdb-hb-") && f.contains("-xc7a50t-")));
    for t in &t {
        assert!(crate::lifecycle::parse_sha_file(&t.sha256).is_some() && t.size > 0, "{t:?}");
        // the file name carries the start of its sha (scripts/image_tarballs.py)
        assert!(t.file.contains(&t.sha256[..12]), "{t:?}");
    }
}

#[test]
fn tarball_parsing_ignores_other_pins_and_arches() {
    let toml = "[base]\nref = \"x\"\n[base.tarball.arm64]\nfile = \"a\"\nsha256 = \"{h}\"\n\
                [opensstore-himbaechel.tarball.amd64]\nfile = \"b\"\nsha256 = \"{h}\"\n\
                [base.tarball.amd64]\nfile = \"c\"\nsize = 5\nsha256 = \"{h}\"\n"
        .replace("{h}", &"ab".repeat(32));
    assert_eq!(default_tarballs(&toml), [Tarball { file: "c".into(), sha256: "ab".repeat(32), size: 5 }]);
}


#[test]
fn settings_gain_missing_keys_and_keep_the_students() {
    let e = |k: &'static str, v: &str| (k, v.to_string());
    let fresh = settings_with("", &[e("a.b", "false"), e("c.d", "[\"x\"]")]).unwrap();
    assert_eq!(fresh, "{\n    \"a.b\": false,\n    \"c.d\": [\"x\"]\n}\n");
    // set already: nothing to write
    assert_eq!(settings_with(&fresh, &[e("a.b", "true")]), None);
    // only the missing one is added, the student's value stays
    let s = settings_with(&fresh, &[e("a.b", "true"), e("x.y", "1")]).unwrap();
    assert!(s.contains("\"a.b\": false") && s.contains("\"x.y\": 1") && !s.contains("\"a.b\": true"), "{s}");
    let theirs = "{\n    \"editor.fontSize\": 15\n}";
    let s = settings_with(theirs, &[e("k", "1")]).unwrap();
    assert!(s.contains("\"editor.fontSize\": 15,\n    \"k\": 1"), "{s}");
    let trailing = "{\n  \"x\": 1,\n}";
    assert!(!settings_with(trailing, &[e("k", "1")]).unwrap().contains(",,"));
    assert_eq!(settings_with("{}", &[e("k", "1")]).unwrap(), "{\n    \"k\": 1\n}\n");
    assert_eq!(settings_with("[1]", &[e("k", "1")]), None);
}

#[test]
fn both_editors_get_a_quiet_trusting_setup() {
    for ed in [Editor::VsCode, Editor::Codium] {
        let s = editor_settings(ed, "file:///etc/shortshift/shortshift.schema.json");
        let get = |k: &str| s.iter().find(|(kk, _)| *kk == k).map(|(_, v)| v.clone());
        assert_eq!(get("security.workspace.trust.enabled").as_deref(), Some("false"));
        assert_eq!(get("workbench.startupEditor").as_deref(), Some("\"none\""));
        assert_eq!(get("telemetry.telemetryLevel").as_deref(), Some("\"off\""));
        for key in ["extensions.autoUpdate", "extensions.autoCheckUpdates", "window.commandCenter",
                    "workbench.layoutControl.enabled", "editor.minimap.enabled"] {
            assert_eq!(get(key).as_deref(), Some("false"), "{key}");
        }
        for (key, value) in [("update.mode", "\"manual\""), ("git.openRepositoryInParentFolders", "\"never\""),
                             ("debug.showInStatusBar", "\"never\""), ("workbench.editor.empty.hint", "\"hidden\"")] {
            assert_eq!(get(key).as_deref(), Some(value), "{key}");
        }
        assert!(get("git.enabled").is_none());
        let associations: serde_json::Value = serde_json::from_str(&get("workbench.editorAssociations").unwrap()).unwrap();
        for extension in ["*.vcd", "*.fst", "*.ghw"] {
            assert_eq!(associations[extension], "surfer.waveformViewer");
        }
        // slang owns .v/.sv/.xdc highlighting and runs through `shortshift lsp slang`
        assert!(get("files.associations").is_none());
        assert_eq!(get("slang.path").as_deref(), Some("\"shortshift\""));
        assert_eq!(get("slang.args").as_deref(), Some(r#"["lsp", "slang"]"#));
        let remote = get("remote.defaultExtensionsIfInstalledLocally").unwrap();
        for x in ed.language_extensions() {
            assert!(remote.contains(x), "{remote}");
        }
        assert!(remote.contains(VAPORVIEW_EXTENSION) && !remote.contains(SURFER_EXTENSION));
        assert!(get("evenBetterToml.schema.associations").unwrap().contains("shortshift\\\\.toml$"));
        // every value is JSON the editor reads
        let file = settings_with("", &s).unwrap();
        assert!(file.starts_with('{') && file.trim_end().ends_with('}'));
    }
    assert!(editor_settings(Editor::VsCode, "x").iter().any(|(k, _)| *k == "chat.disableAIFeatures"));
}

#[test]
fn user_tasks_merge_keeps_students_tasks_and_is_repeatable() {
    let fresh = tasks_with("").unwrap();
    let defaults: serde_json::Value = serde_json::from_str(crate::editors::EDITOR_TASKS).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&fresh).unwrap(), defaults);
    assert_eq!(tasks_with(&fresh), None);
    let theirs = r#"{"version":"2.0.0","tasks":[
        {"label":"student task","command":"echo mine"},
        {"label":"shortshift: sim","command":"echo custom sim"}
    ]}"#;
    let merged = tasks_with(theirs).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&merged).unwrap();
    assert_eq!(parsed["tasks"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["tasks"][0]["command"], "echo mine");
    assert_eq!(parsed["tasks"][1]["command"], "echo custom sim");
    assert_eq!(parsed["tasks"][2], defaults["tasks"][0]);
    assert_eq!(parsed["tasks"][3], defaults["tasks"][2]);
    assert_eq!(tasks_with(&merged), None);
    let commented = "{\"tasks\":[{\"label\":\"mine\"}, // keep\n],}";
    let merged = tasks_with(commented).unwrap();
    assert!(merged.contains("// keep"));
    assert_eq!(tasks_with(&merged), None);
    for invalid in ["[]", "{\"tasks\":{}}", "{\"tasks\":[oops]}"] {
        assert_eq!(tasks_with(invalid), None);
    }
}

#[test]
fn writes_user_tasks_beside_settings_for_both_windows_editors() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("shortshift-user-tasks-{}-{unique}", std::process::id()));
    for editor in [Editor::VsCode, Editor::Codium] {
        let settings = root.join(editor.config_dir_name()).join("User").join("settings.json");
        let tasks = settings.with_file_name("tasks.json");
        crate::write_editor_tasks(&tasks);
        let first = std::fs::read_to_string(&tasks).unwrap();
        assert_eq!(tasks_with(&first), None);
        crate::write_editor_tasks(&tasks);
        assert_eq!(std::fs::read_to_string(&tasks).unwrap(), first);
        assert!(!settings.exists());
        // A file that cannot be read as text must not be replaced with defaults.
        std::fs::write(&tasks, [0xff]).unwrap();
        crate::write_editor_tasks(&tasks);
        assert_eq!(std::fs::read(&tasks).unwrap(), [0xff]);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn codium_opens_wsl_folders_directly_and_has_no_verible() {
    assert_eq!(Editor::VsCode.wsl_extension(), Some("ms-vscode-remote.remote-wsl"));
    // Open Remote - WSL loses its server (see wsl_extension): VSCodium opens folders directly
    assert_eq!(Editor::Codium.wsl_extension(), None);
    let s = wsl_terminal_settings(DISTRO);
    let term = s.iter().find(|(k, _)| *k == "terminal.integrated.profiles.windows").unwrap();
    assert!(term.1.contains("\"C:\\\\Windows\\\\System32\\\\wsl.exe\"") && term.1.contains("\"shortshift\""), "{}", term.1);
    for editor in [Editor::VsCode, Editor::Codium] {
        assert!(editor.language_extensions().contains(&"Hudson-River-Trading.vscode-slang"));
        assert!(!editor.language_extensions().contains(&"CHIPSAlliance.verible"));
    }
    let c = Choices { codium: true, vscode: false, ..Choices::default() };
    assert_eq!(Choices::parse(&c.format()), c);
}

#[test]
fn only_the_linux_files_wait_for_wsl() {
    let all = Choices { usbipd: true, opensstore: true, openxc7: true, codium: false, vscode: true, surfer: true };
    let f = fetches(&all, &Have::default(), 3);
    let (later, now): (Vec<Fetch>, Vec<Fetch>) = f.into_iter().partition(|f| f.waits_for_wsl());
    assert_eq!(now, [Fetch::UsbipdMsi, Fetch::Editor(Editor::VsCode), Fetch::SurferZip]);
    assert_eq!(later, [Fetch::Rootfs, Fetch::Image(0), Fetch::Image(1), Fetch::Image(2)]);
    assert!(!Fetch::SurferZip.waits_for_wsl());
}
