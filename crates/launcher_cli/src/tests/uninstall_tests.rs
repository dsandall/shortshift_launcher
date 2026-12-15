use super::*;

#[test]
fn setup_record_and_surfer_live_in_the_home() {
    let home = ShortshiftHome { root: PathBuf::from("/home/u/.shortshift") };
    assert_eq!(setup_record(&home), Path::new("/home/u/.shortshift/manager/setup-installed.txt"));
    assert_eq!(surfer_dir(&home), Path::new("/home/u/.shortshift/tools/surfer"));
}

#[cfg(unix)]
#[test]
fn only_a_surfer_link_into_the_home_is_removed() {
    let d = std::env::temp_dir().join(format!("ss-uninstall-surfer-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let (bin, sd) = (d.join("bin"), d.join("home/tools/surfer"));
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&sd).unwrap();
    let exe = bin.join("shortshift");
    fs::write(&exe, b"x").unwrap();
    std::os::unix::fs::symlink(sd.join("surfer"), bin.join("surfer")).unwrap();
    assert_eq!(surfer_link(&exe, &sd), Some(bin.join("surfer")));
    // relative link into the same folder
    fs::remove_file(bin.join("surfer")).unwrap();
    std::os::unix::fs::symlink("../home/tools/surfer/surfer", bin.join("surfer")).unwrap();
    assert_eq!(surfer_link(&exe, &sd), Some(bin.join("surfer")));
    // someone else's surfer stays
    fs::remove_file(bin.join("surfer")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/surfer", bin.join("surfer")).unwrap();
    assert_eq!(surfer_link(&exe, &sd), None);
    fs::remove_file(bin.join("surfer")).unwrap();
    fs::write(bin.join("surfer"), b"own").unwrap();
    assert_eq!(surfer_link(&exe, &sd), None);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn setup_record_keys_this_launcher_can_undo() {
    // usbipd-win is Windows-only; unknown keys are left alone
    let got = parse_setup_record("surfer-app\nusbipd-win\nvscode\nvscode\nsomething-newer\n");
    assert_eq!(got, [Extra::SurferApp, Extra::Vscode]);
    assert_eq!(undo_command(Extra::Vscode, "linux").unwrap(), ["sudo", "apt", "remove", "-y", "code"]);
    assert_eq!(undo_command(Extra::Vscode, "macos").unwrap(), ["brew", "uninstall", "--cask", "visual-studio-code"]);
    assert_eq!(undo_command(Extra::SurferExtension, "linux").unwrap()[0], "code");
    assert_eq!(undo_command(Extra::SurferApp, "macos"), None);
    assert_eq!(parse_setup_record("vscodium\n"), [Extra::Codium]);
    assert_eq!(undo_command(Extra::Codium, "linux").unwrap(), ["sudo", "apt", "remove", "-y", "codium"]);
    assert_eq!(undo_command(Extra::Codium, "macos").unwrap(), ["brew", "uninstall", "--cask", "vscodium"]);
    assert_eq!(undo_command(Extra::Codium, "arch").unwrap(), ["paru", "-R", "vscodium-bin"]);
    assert_eq!(undo_command(Extra::Vscode, "arch").unwrap(), ["paru", "-R", "visual-studio-code-bin"]);
    assert!(parse_setup_record("").is_empty());
}

#[cfg(unix)]
#[test]
fn only_an_ss_link_to_this_launcher_is_removed() {
    let d = std::env::temp_dir().join(format!("ss-uninstall-link-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let exe = d.join("shortshift");
    fs::write(&exe, b"x").unwrap();
    let exe = exe.canonicalize().unwrap();
    // install.sh's link
    std::os::unix::fs::symlink("shortshift", d.join("ss")).unwrap();
    assert_eq!(ss_link(&exe), Some(exe.parent().unwrap().join("ss")));
    // iproute2's ss (or anything else that is not a link to us) stays
    fs::remove_file(d.join("ss")).unwrap();
    fs::write(d.join("ss"), b"iproute2").unwrap();
    assert_eq!(ss_link(&exe), None);
    fs::remove_file(d.join("ss")).unwrap();
    fs::write(d.join("other"), b"y").unwrap();
    std::os::unix::fs::symlink("other", d.join("ss")).unwrap();
    assert_eq!(ss_link(&exe), None);
    fs::remove_file(d.join("ss")).unwrap();
    assert_eq!(ss_link(&exe), None);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn installer_lines_are_stripped_with_their_blank_line() {
    let rc = "alias ll='ls -l'\n\n# added by the shortshift installer\ncase \":$PATH:\" in *) ;; esac\nexport EDITOR=vim\n";
    assert_eq!(strip_installer_lines(rc).unwrap(), "alias ll='ls -l'\nexport EDITOR=vim\n");
}

#[test]
fn files_without_the_mark_are_left_alone() {
    assert_eq!(strip_installer_lines("export PATH=$HOME/bin:$PATH\n"), None);
    assert_eq!(strip_installer_lines(""), None);
}

#[test]
fn fish_file_strips_to_empty() {
    let fish = "\n# added by the shortshift installer\nfish_add_path -g \"/home/u/.local/bin\"\n";
    assert_eq!(strip_installer_lines(fish).unwrap().trim(), "");
}

#[test]
fn repeated_marks_and_a_missing_final_newline() {
    let rc = "a\n\n# added by the shortshift installer\nline1\nb\n\n# added by the shortshift installer\nline2";
    assert_eq!(strip_installer_lines(rc).unwrap(), "a\nb\n");
}

#[test]
fn local_build_tags_are_recognized() {
    assert!(is_local_build_tag("shortshift-chipdb:xc7k480tffg1156"));
    assert!(is_local_build_tag("shortshift-chipdb-gen:hb-480f879393da-db6ce4c9-3e7cea264bc0"));
    assert!(is_local_build_tag("shortshift-shortshift-crates:local"));
    assert!(!is_local_build_tag("ghcr.io/dsandall/shortshift-base:4"));
    assert!(!is_local_build_tag("shortshift-wsl:latest"));
    assert!(!is_local_build_tag("debian:trixie"));
}

#[test]
fn image_names_dedupe_in_order() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let got = image_names(
        &s(&["ref/base:4", "ref/oxc:b4"]),
        &s(&["ref/base:3", "ref/base:4"]),
        &s(&["sha256:aa", ""]),
        &s(&["shortshift-chipdb:x"]),
    );
    assert_eq!(got, s(&["ref/base:4", "ref/oxc:b4", "ref/base:3", "shortshift-chipdb:x", "sha256:aa"]));
}

/// A sandbox standing in for a user's home folder used as SHORTSHIFT_HOME. Every path the
/// test removes is asserted to be inside it first.
#[cfg(unix)]
fn sandbox(tag: &str) -> PathBuf {
    let d = crate::testutil::scratch(tag);
    assert!(d.starts_with(std::env::temp_dir()) && d != std::env::temp_dir(), "{} is not a scratch dir", d.display());
    d
}

#[cfg(unix)]
#[test]
fn uninstall_removes_only_the_launchers_files_from_a_shared_folder() {
    let root = sandbox("uninstall-shared-home");
    // the user's own files, including names the launcher also uses
    for (f, body) in [
        ("Documents/thesis.tex", "mine"),
        (".bashrc", "mine"),
        ("examples/my_design.v", "mine"),
        ("modules/notes.txt", "mine"),
    ] {
        fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
        fs::write(root.join(f), body).unwrap();
    }
    // a 0.1.0 launcher already unpacked here (its stamp is what lets a newer one continue)
    fs::create_dir_all(root.join("manager")).unwrap();
    fs::write(root.join(crate::SHARE_STAMP_FILE), "old").unwrap();
    let home = ShortshiftHome { root: root.clone() };
    home.ensure_home().unwrap();
    fs::create_dir_all(root.join("chipdb")).unwrap();
    fs::write(root.join("chipdb/x.bin"), "db").unwrap();
    fs::write(root.join("default"), "opensstore\n").unwrap();
    assert!(root.join("modules/images.toml").is_file() && root.join("examples/rca/rca.v").is_file());

    let share = share_paths();
    let owned = owned_paths(&root, &share);
    assert!(owned.iter().all(|p| p.starts_with(&root)), "a target is outside the sandbox");
    assert!(!owned.iter().any(|p| p.ends_with("Documents") || p.ends_with("examples") || p.ends_with("modules")));
    assert_eq!(home.foreign_entries(), [".bashrc", "Documents"]);

    let (left, failed) = remove_owned(&root, &share);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(left, [".bashrc", "Documents", "examples", "modules"]);
    for f in ["Documents/thesis.tex", ".bashrc", "examples/my_design.v", "modules/notes.txt"] {
        assert_eq!(fs::read_to_string(root.join(f)).unwrap(), "mine", "{f}");
    }
    for gone in ["manager", "chipdb", "default", "crates", "scripts", "images", "examples/rca", "modules/sta", "modules/images.toml"] {
        assert!(!root.join(gone).exists(), "{gone} is still there");
    }
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn uninstall_removes_a_home_of_its_own_entirely() {
    let root = sandbox("uninstall-own-home").join(".shortshift");
    let home = ShortshiftHome { root: root.clone() };
    home.ensure_home().unwrap();
    fs::create_dir_all(root.join("image-cache")).unwrap();
    fs::write(root.join("image-cache/base.tar.zst"), "x").unwrap();
    let (left, failed) = remove_owned(&root, &share_paths());
    assert!(left.is_empty() && failed.is_empty(), "{left:?} {failed:?}");
    assert!(!root.exists());
    assert!(root.parent().unwrap().is_dir(), "the folder around the home stays");
}

#[test]
fn owned_paths_never_leave_the_home() {
    let root = Path::new("/nonexistent-ss-home");
    // nothing exists there, so nothing is named; and a path with `..` is never joined
    assert!(owned_paths(root, &["../etc/passwd", "/etc/passwd"]).is_empty());
}
