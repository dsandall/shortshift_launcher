use super::*;

#[test]
fn record_round_trips_and_ignores_unknown_lines() {
    let t = record_with("", Extra::Vscode);
    let t = record_with(&t, Extra::Usbipd);
    let t = record_with(&t, Extra::Vscode);
    assert_eq!(t, "usbipd-win\nvscode\n");
    assert_eq!(parse_record("vscode\r\nsomething-newer\nsurfer-app\n"), [Extra::Vscode, Extra::SurferApp]);
    for e in Extra::ALL {
        assert_eq!(Extra::from_key(e.key()), Some(e));
    }
}

#[test]
fn uninstall_offers_only_what_setup_installed_and_is_still_there() {
    let recorded = [Extra::Usbipd, Extra::SurferApp];
    let present = |e: Extra| matches!(e, Extra::Usbipd | Extra::Vscode | Extra::SurferExtension);
    assert_eq!(offers(&recorded, &present), [Extra::Usbipd]);
    // VS Code and the extension were there already (or setup predates the record)
    assert_eq!(left_alone(&recorded, &present), [Extra::Vscode, Extra::SurferExtension]);
}

#[test]
fn versions_and_sha_files() {
    assert_eq!(norm_version("v0.2.0").as_deref(), Some("0.2.0"));
    assert_eq!(norm_version(" 0.3.0-rc.1 ").as_deref(), Some("0.3.0-rc.1"));
    assert_eq!(norm_version("0.2"), None);
    assert_eq!(norm_version("<html>"), None);
    assert_eq!(parse_version_file("# latest\n\n0.2.1\n").as_deref(), Some("0.2.1"));
    assert_eq!(parse_version_file("Not Found"), None);
    let hex = "1c984914aec944de19b64eff232421439629699f8138e3ddc29301175bc6d938";
    assert_eq!(parse_sha_file(&format!("{}  shortshift.exe\r\n", hex.to_uppercase())).as_deref(), Some(hex));
    assert_eq!(parse_sha_file("abc"), None);
}

#[test]
fn the_exe_and_the_launcher_share_a_version() {
    let launcher = include_str!("../../../launcher_cli/Cargo.toml");
    let line = launcher.lines().find(|l| l.starts_with("version")).unwrap();
    assert!(line.contains(&format!("\"{VERSION}\"")), "launcher_cli is {line}, the exe is {VERSION}");
}

#[test]
fn path_without_drops_only_that_folder() {
    let p = r"C:\Windows;C:\Users\a\AppData\Local\Programs\shortshift\;C:\tools;;";
    assert_eq!(path_without(p, r"c:\users\a\appdata\local\programs\shortshift"), r"C:\Windows;C:\tools");
    assert_eq!(path_without(r"C:\tools", r"C:\x"), r"C:\tools");
    assert_eq!(path_without("", r"C:\x"), "");
}

#[test]
fn apps_and_features_entry_runs_this_uninstall() {
    let v = uninstall_values(r"C:\Users\a\AppData\Local\Programs\shortshift", "0.2.0");
    let get = |n: &str| v.iter().find(|(k, _, _)| *k == n).map(|(_, _, d)| d.clone()).unwrap();
    assert_eq!(get("UninstallString"), r#""C:\Users\a\AppData\Local\Programs\shortshift\shortshift.exe" uninstall"#);
    assert_eq!(get("QuietUninstallString"), r#""C:\Users\a\AppData\Local\Programs\shortshift\shortshift.exe" uninstall --yes"#);
    assert_eq!(get("DisplayVersion"), "0.2.0");
    assert!(v.iter().all(|(_, t, _)| *t == "REG_SZ" || *t == "REG_DWORD"));
}

#[test]
fn left_overs_are_renamed_exes_only() {
    assert!(is_left_over("shortshift.exe.old-1234"));
    assert!(is_left_over("ss.exe.old"));
    assert!(!is_left_over("shortshift.exe"));
    assert!(!is_left_over("ss.exe"));
    assert!(!is_left_over("shortshift.exe.old-1.exe"));
}

#[test]
fn flags_parse() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_flags(&s(&["--check", "--version", "v0.2.0"]), true).unwrap(),
        Flags { check: true, yes: false, version: Some("0.2.0".into()) }
    );
    assert_eq!(parse_flags(&s(&["--version=0.3.0", "-y"]), true).unwrap().version.as_deref(), Some("0.3.0"));
    assert!(parse_flags(&s(&["--version"]), true).is_err());
    assert!(parse_flags(&s(&["--version", "x"]), true).is_err());
    assert!(parse_flags(&s(&["--check"]), false).is_err());
    assert!(parse_flags(&s(&["--yes"]), false).unwrap().yes);
}
