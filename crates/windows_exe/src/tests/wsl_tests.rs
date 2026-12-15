use super::*;

#[test]
fn windows_paths_map_into_wsl() {
    assert_eq!(win_to_wsl(r"C:\Users\Ann\proj").as_deref(), Some("/mnt/c/Users/Ann/proj"));
    assert_eq!(win_to_wsl("d:/fpga/").as_deref(), Some("/mnt/d/fpga"));
    assert_eq!(win_to_wsl(r"C:\").as_deref(), Some("/mnt/c"));
    assert_eq!(win_to_wsl(r"\\wsl$\Ubuntu\home\ann\x").as_deref(), Some("/home/ann/x"));
    assert_eq!(win_to_wsl(r"\\wsl.localhost\Ubuntu\home").as_deref(), Some("/home"));
    for not in ["proj", "--flow", "bind", "a:b", "./x"] {
        assert_eq!(win_to_wsl(not), None, "{not}");
    }
}

#[test]
fn args_translate_paths_and_option_values_only() {
    let a: Vec<String> = ["build", "--project", r"C:\p", "--floorplan=D:\\fp\\a.json", "--flow", "bind"]
        .map(String::from)
        .into();
    assert_eq!(
        translate_args(&a),
        ["build", "--project", "/mnt/c/p", "--floorplan=/mnt/d/fp/a.json", "--flow", "bind"]
    );
}

#[test]
fn wsl_list_output_decodes_from_utf16() {
    let s = "Ubuntu\r\ndocker-desktop\r\n";
    let mut b = vec![0xff, 0xfe];
    for u in s.encode_utf16() {
        b.extend(u.to_le_bytes());
    }
    assert_eq!(parse_distros(&decode_wsl_output(&b)), ["Ubuntu", "docker-desktop"]);
    assert_eq!(parse_distros(&decode_wsl_output(b"Debian\n")), ["Debian"]);
}

#[test]
fn linux_user_names_are_valid() {
    assert_eq!(linux_user("Ann Smith"), "ann_smith");
    assert_eq!(linux_user("1st"), "_1st");
    assert_eq!(linux_user("Ännë"), "_nn_");
    assert_eq!(linux_user("..."), "user");
}

#[test]
fn wsl_conf_sets_systemd_and_default_user_keeping_the_rest() {
    let (t, c) = wsl_conf("", "ann");
    assert!(c);
    assert!(t.contains("[boot]\nsystemd=true") && t.contains("[user]\ndefault=ann"), "{t}");
    let (t2, c2) = wsl_conf(&t, "ann");
    assert!(!c2);
    assert_eq!(t, t2);
    let (t3, c3) = wsl_conf("[network]\nhostname=box\n[boot]\nsystemd=false\n", "ann");
    assert!(c3);
    assert!(t3.contains("[network]\nhostname=box"), "{t3}");
    assert!(t3.contains("systemd=true") && !t3.contains("systemd=false"), "{t3}");
}

#[test]
fn usbipd_list_finds_the_digilent_cable() {
    let list = "Connected:\nBUSID  VID:PID    DEVICE                                                        STATE\n\
                2-3    0403:6010  USB Serial Converter A, USB Serial Converter B             Not shared\n\
                1-4    046d:c52b  Logitech USB Input Device                                  Not shared\n";
    assert_eq!(usbipd_find(list, "0403:6010"), Some(("2-3".into(), "Not shared".into())));
    assert_eq!(usbipd_find(list, "1209:0001"), None);
}

#[test]
fn a_pending_restart_is_recognized_from_wsl_output() {
    let out = "wsl: Failed to detect nested virtualization support, error: HCS_E_SERVICE_NOT_AVAILABLE\n\
               The operation could not be started because a required feature is not installed.\n\
               Error code: Wsl/Service/RegisterDistro/CreateVm/HCS/HCS_E_SERVICE_NOT_AVAILABLE";
    assert!(needs_restart(out));
    assert!(!needs_restart("The distribution name already exists."));
}

#[test]
fn powershell_strings_escape_single_quotes() {
    assert_eq!(ps_quote(r"C:\Users\O'Brien\x.msi"), r"'C:\Users\O''Brien\x.msi'");
    assert_eq!(ps_quote("plain"), "'plain'");
}

#[test]
fn start_process_arguments_keep_paths_with_spaces_whole() {
    let msi = r"C:\Users\First Last\AppData\Local\Temp\usbipd.msi";
    assert_eq!(
        ps_argument_list(&["/i", msi, "/qn"]),
        r#"'/i','"C:\Users\First Last\AppData\Local\Temp\usbipd.msi"','/qn'"#
    );
    assert_eq!(ps_argument_list(&[r"C:\Users\O'Brien Smith\a.msi"]), r#"'"C:\Users\O''Brien Smith\a.msi"'"#);
}
