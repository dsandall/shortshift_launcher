use super::*;

#[test]
fn crlf_files_flags_make_shell_and_python_only() {
    let d = crate::testutil::scratch("doctor-crlf");
    std::fs::write(d.join("Makefile"), "all:\r\n\techo hi\r\n").unwrap();
    std::fs::write(d.join("gen.py"), "print(1)\n").unwrap();
    std::fs::write(d.join("top.v"), "module top;\r\nendmodule\r\n").unwrap();
    assert_eq!(crlf_files(&d), ["Makefile"]);
}

#[test]
fn docker_errors_are_told_apart() {
    use super::{DockerDown, classify_docker_error};
    assert_eq!(
        classify_docker_error("permission denied while trying to connect to the docker API at unix:///var/run/docker.sock"),
        DockerDown::PermissionDenied
    );
    assert_eq!(
        classify_docker_error("Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?"),
        DockerDown::NotRunning
    );
}

#[test]
fn docker_install_hint_follows_the_distro() {
    use super::docker_install_hint;
    assert!(docker_install_hint("ID=ubuntu\nID_LIKE=debian\n").contains("apt install docker.io"));
    assert!(docker_install_hint("ID=cachyos\nID_LIKE=arch\n").contains("pacman -S docker"));
    assert!(docker_install_hint("ID=\"endeavouros\"\nID_LIKE=\"arch\"\n").contains("pacman"));
    assert!(docker_install_hint("ID=fedora\n").contains("not tested on Fedora"));
    assert!(docker_install_hint("ID=nixos\n").contains("docs.docker.com"));
}

#[test]
fn docker_group_hint_knows_a_stale_login() {
    use super::docker_group_hint;
    let group = "sudo:x:27:student\ndocker:x:112:student\n";
    assert!(docker_group_hint("student", group, "student sudo").contains("log out and back in"));
    assert!(docker_group_hint("student", group, "student sudo").contains("newgrp"));
    assert!(docker_group_hint("ann", group, "ann").contains("usermod -aG docker"));
}

#[test]
fn editor_lines_without_vscode() {
    let c = editor_checks_for(crate::editors::Editor::VsCode, None, &[], None);
    let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["vscode"], "no extensions line without VS Code; no Surfer line unless installed");
    assert!(c.iter().all(|c| !c.ok && c.section == Section::Optional));
    let native = editor_checks_for(crate::editors::Editor::VsCode, None, &[], Some(std::path::Path::new("/opt/surfer/surfer")));
    assert!(native[1].name == "surfer" && native[1].ok && native[1].detail.contains("/opt/surfer/surfer"));
}

#[test]
fn editor_lines_with_vscode() {
    let code = std::path::Path::new("/usr/bin/code");
    let c = editor_checks_for(crate::editors::Editor::VsCode, Some(code), &["mshr-h.veriloghdl".into()], None);
    let ext = c.iter().find(|c| c.name == "vscode ext").unwrap();
    assert!(!ext.ok && ext.detail == "3 of 3 missing", "{}", ext.detail);
    assert_eq!(ext.fix.as_deref(), Some("shortshift setup --with code"));
    let all: Vec<String> = crate::setup::EXTENSIONS.iter().map(|e| e.to_lowercase()).collect();
    let c = editor_checks_for(crate::editors::Editor::VsCode, Some(code), &all, None);
    assert!(c.iter().all(|c| c.ok));
    assert_eq!(c.iter().find(|c| c.name == "vscode ext").unwrap().detail, "slang, Vaporview, TOML");
    assert!(c.iter().all(|c| c.name != "surfer"), "Surfer's extension is not the waveform viewer any more");
}

#[test]
fn setup_hint_names_the_marks_of_what_setup_fixes() {
    let ck = |name: &str, ok: bool, section: Section| Check { name: name.into(), ok, detail: String::new(), fix: None, section };
    // VS Code missing on its own is a choice, not a gap
    let only_code = [ck("toolchain", true, Section::Required), ck("vscode", false, Section::Optional), ck("surfer", true, Section::Optional)];
    assert_eq!(setup_hint(&only_code, "linux", "!!", "--"), None);
    let ext = [ck("vivado", false, Section::Optional), ck("vscodium ext", false, Section::Optional)];
    assert_eq!(
        setup_hint(&ext, "macos", "!!", "--").as_deref(),
        Some("run `shortshift setup` to fix the items marked --")
    );
    // Surfer is an extra: its absence is not something setup fixes
    assert_eq!(setup_hint(&[ck("surfer", false, Section::Optional)], "linux", "!!", "--"), None);
    let both = [ck("toolchain", false, Section::Required), ck("vscode ext", false, Section::Optional)];
    assert!(setup_hint(&both, "linux", "!!", "--").unwrap().ends_with("marked !! and --"));
    assert_eq!(setup_hint(&both, "wsl", "!!", "--"), None, "on WSL setup is shortshift.exe's");
    let no_docker = [ck("docker", false, Section::Required), ck("toolchain", false, Section::Required)];
    assert_eq!(setup_hint(&no_docker, "linux", "!!", "--"), None, "no toolchain without Docker");
}

#[test]
fn editor_lines_with_only_vscodium() {
    let codium = std::path::Path::new("/usr/bin/codium");
    let exts: Vec<String> = ["lramseyer.vaporview", "hudson-river-trading.vscode-slang", "tamasfe.even-better-toml"].map(String::from).into();
    let c = editor_checks_for(crate::editors::Editor::Codium, Some(codium), &exts, None);
    let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["vscodium", "vscodium ext"]);
    assert!(c.iter().all(|c| c.ok), "slang and Vaporview are on Open VSX");
    let c = editor_checks_for(crate::editors::Editor::Codium, Some(codium), &[], None);
    assert_eq!(c[1].detail, "3 of 3 missing");
    assert_eq!(c[1].fix.as_deref(), Some("shortshift setup --with codium"));
}

#[test]
fn a_failed_command_names_the_docker_fix() {
    use super::{docker_group_hint, docker_note};
    let group = "docker:x:126:student\n";
    let fix = docker_group_hint("student", group, "student sudo");
    let note = docker_note("installed, but this login cannot access Docker (permission denied)", &fix);
    assert!(note.starts_with("Docker is installed, but this login cannot access Docker"), "{note}");
    assert!(note.contains("log out and back in") && note.contains("newgrp docker"), "{note}");
}
