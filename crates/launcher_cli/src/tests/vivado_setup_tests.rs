use super::*;
use std::fs;

fn detected(path: std::path::PathBuf) -> Detected {
    Detected {
        version: "2025.2".into(),
        path,
        usable_from_builds: true,
    }
}

#[test]
fn records_only_config_and_preserves_existing_user_bytes() {
    let root = crate::testutil::scratch("vivado-record");
    let found = detected(root.join("Vivado/2025.2/bin/vivado"));
    assert_eq!(record(&root, &found).unwrap(), Record::Written);
    let config = root.join("modules/vivado/config.mk");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("VIVADO_BIN := '"));
    assert!(text.contains(found.path.to_str().unwrap()));
    assert_eq!(
        fs::read_dir(root.join("modules/vivado")).unwrap().count(),
        1,
        "no install marker or download"
    );
    assert_eq!(record(&root, &found).unwrap(), Record::ExistingConfig);
    fs::write(&config, b"# user config\r\nVIVADO_BIN = /custom/vivado\r\n").unwrap();
    let before = fs::read(&config).unwrap();
    assert_eq!(
        record(&root, &detected(root.join("newer/vivado"))).unwrap(),
        Record::ExistingConfig
    );
    assert_eq!(fs::read(&config).unwrap(), before);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn even_empty_user_configs_are_not_overwritten() {
    let root = crate::testutil::scratch("vivado-empty-config");
    fs::create_dir_all(root.join("modules/vivado")).unwrap();
    let config = root.join("modules/vivado/config.mk");
    fs::write(&config, "").unwrap();
    assert_eq!(
        record(&root, &detected(root.join("vivado"))).unwrap(),
        Record::ExistingConfig
    );
    assert_eq!(fs::read_to_string(config).unwrap(), "");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn windows_detection_cannot_be_recorded_as_wsl_usable() {
    let root = crate::testutil::scratch("vivado-windows-not-usable");
    let mut found = detected(std::path::PathBuf::from(
        r"C:\AMD\2025.2\Vivado\bin\vivado.bat",
    ));
    found.usable_from_builds = false;
    assert_eq!(record(&root, &found).unwrap(), Record::NotUsable);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn existing_config_symlinks_are_not_followed_or_replaced() {
    let root = crate::testutil::scratch("vivado-config-symlink");
    fs::create_dir_all(root.join("modules/vivado")).unwrap();
    let external = root.join("user.mk");
    fs::write(&external, "user content").unwrap();
    std::os::unix::fs::symlink(&external, root.join("modules/vivado/config.mk")).unwrap();
    assert_eq!(
        record(&root, &detected(root.join("vivado"))).unwrap(),
        Record::ExistingConfig
    );
    assert_eq!(fs::read_to_string(external).unwrap(), "user content");
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn make_and_shell_receive_the_exact_path_with_spaces_dollars_hashes_and_quotes() {
    use std::os::unix::fs::PermissionsExt;
    let root = crate::testutil::scratch("vivado-config-quoting");
    let executable = root.join("a space $dollar #hash 'quote/vivado");
    fs::create_dir_all(executable.parent().unwrap()).unwrap();
    fs::write(&executable, "#!/bin/sh\nprintf '%s\\n' \"$0\"\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    record(&root, &detected(executable.clone())).unwrap();
    // Exercise exactly how vivado.mk consumes the variable, without running Vivado.
    fs::write(
        root.join("Makefile"),
        "include modules/vivado/config.mk\nall:\n\t@$(VIVADO_BIN)\n",
    )
    .unwrap();
    let output = std::process::Command::new("make")
        .args(["--no-print-directory", "-s"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        executable.to_str().unwrap()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn newline_paths_cannot_inject_make_rules() {
    let root = crate::testutil::scratch("vivado-config-injection");
    assert!(record(&root, &detected(root.join("bad\npath"))).is_err());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}
