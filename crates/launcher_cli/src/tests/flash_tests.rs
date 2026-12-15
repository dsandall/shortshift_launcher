use super::*;

fn stream(idcode: &str, part: &str) -> Vec<u8> {
    let mut b = format!("hdr {part};Date").into_bytes();
    b.extend([0xff, 0xff, 0xaa, 0x99]);
    b.extend(IDCODE_CMD);
    b.extend(hex(idcode));
    b.extend([0x20, 0x00, 0x00, 0x00]);
    b
}

#[test]
fn a_50t_stream_is_patched_for_basys3() {
    let bits = stream("0362c093", "xc7a50tcpg236-1");
    let out = adapt(&bits, "basys3").unwrap().expect("patched");
    assert_eq!(read_idcode(&out).as_deref(), Some("0362d093"));
    assert!(find(&out, b"xc7a35tcpg236-1").is_some());
    assert!(find(&out, b"xc7a50tcpg236-1").is_none());
    assert_eq!(out.len(), bits.len());
}

#[test]
fn a_native_35t_stream_flashes_as_built() {
    assert!(adapt(&stream("0362d093", "xc7a35tcpg236-1"), "basys3").unwrap().is_none());
}

#[test]
fn a_stream_without_idcode_flashes_as_built() {
    assert!(adapt(b"no idcode write here", "basys3").unwrap().is_none());
}

#[test]
fn a_known_board_refuses_a_foreign_die_and_other_boards_pass_through() {
    assert!(adapt(&stream("13631093", "xc7a100tcsg324-1"), "basys3").is_err());
    // a board outside the table gets the stream as built; openFPGALoader checks the die
    assert!(adapt(&stream("0362c093", "xc7a50tcpg236-1"), "arty").unwrap().is_none());
}

#[test]
fn the_target_is_inferred_only_for_table_boards() {
    let a50 = stream("0362c093", "xc7a50tcpg236-1");
    assert_eq!(infer_target(&a50), Ok(Target::Board("basys3".into())));
    let k480 = stream("03751093", "xc7k480tffg1156-2");
    assert!(infer_target(&k480).unwrap_err().contains("--cable"));
}

#[test]
#[ignore = "needs FLASH_XCHECK_IN / FLASH_XCHECK_OUT"]
fn cross_check_real_bitstream() {
    let i = std::env::var("FLASH_XCHECK_IN").unwrap();
    let o = std::env::var("FLASH_XCHECK_OUT").unwrap();
    let bits = std::fs::read(i).unwrap();
    std::fs::write(o, adapt(&bits, "basys3").unwrap().unwrap()).unwrap();
}

#[test]
fn flash_can_pick_one_toolchains_newest_bitstream() {
    let p = std::env::temp_dir().join(format!("ss-flash-tc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    for d in ["build/vivado", "build/opensstore", "build/opensstore-bind"] {
        std::fs::create_dir_all(p.join(d)).unwrap();
    }
    std::fs::write(p.join("build/vivado/top.bit"), "v").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(p.join("build/opensstore/top.bit"), "o").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(p.join("build/opensstore-bind/bind.bit"), "b").unwrap();
    assert_eq!(newest_bitstream_of(&p, "vivado").unwrap(), p.join("build/vivado/top.bit"));
    assert_eq!(newest_bitstream_of(&p, "opensstore").unwrap(), p.join("build/opensstore-bind/bind.bit"));
    assert!(newest_bitstream_of(&p, "openxc7").is_none());
    assert_eq!(newest_bitstream(&p).unwrap(), p.join("build/opensstore-bind/bind.bit"));
    let _ = std::fs::remove_dir_all(&p);
}


#[test]
fn the_programmer_is_found_in_sysfs() {
    let d = crate::testutil::scratch("flash-sysfs");
    assert!(!usb_device_present(&d, "0403", "6010"));
    for (dev, vid, pid) in [("1-1", "1d6b", "0002"), ("1-2", "0403", "6010\n")] {
        fs::create_dir_all(d.join(dev)).unwrap();
        fs::write(d.join(dev).join("idVendor"), vid).unwrap();
        fs::write(d.join(dev).join("idProduct"), pid).unwrap();
    }
    assert!(usb_device_present(&d, "0403", "6010"));
    assert!(!usb_device_present(&d, "0403", "6014"));
    assert!(!usb_device_present(&d.join("missing"), "0403", "6010"));
}

#[test]
fn windows_exe_paths_map_to_the_wsl_mount() {
    assert_eq!(
        windows_to_wsl_path(r"C:\Users\First Last\AppData\Local\Programs\shortshift\shortshift.exe"),
        Some(PathBuf::from("/mnt/c/Users/First Last/AppData/Local/Programs/shortshift/shortshift.exe"))
    );
    assert_eq!(windows_to_wsl_path("/usr/bin/x"), None);
    assert_eq!(windows_to_wsl_path("C:"), None);
}

#[test]
fn flash_attaches_through_windows_only_in_wsl_without_a_board() {
    let exe = PathBuf::from("/mnt/c/x/shortshift.exe");
    assert_eq!(attach_plan("wsl", false, Some(exe.clone())), Attach::Through(exe.clone()));
    // already attached (shortshift.exe flash from PowerShell attached it first)
    assert_eq!(attach_plan("wsl", true, Some(exe.clone())), Attach::Nothing);
    // a WSL that shortshift.exe did not set up, and plain Linux
    assert_eq!(attach_plan("wsl", false, None), Attach::Nothing);
    assert_eq!(attach_plan("linux", false, Some(exe)), Attach::Nothing);
}

#[test]
fn the_recorded_windows_exe_must_exist() {
    let d = crate::testutil::scratch("flash-record");
    let rec = d.join("windows-exe");
    assert_eq!(windows_exe(&rec), None);
    fs::write(&rec, "C:\\nowhere\\shortshift.exe\r\n").unwrap();
    assert_eq!(windows_exe(&rec), None);
}

#[test]
fn the_host_programmer_comes_first_and_the_image_backs_it_up_on_linux() {
    assert_eq!(next_programmer(true, true, true), Programmer::Host);
    assert_eq!(next_programmer(false, true, true), Programmer::Image);
    assert_eq!(next_programmer(false, true, false), Programmer::None, "Docker on macOS has no USB");
    assert_eq!(next_programmer(false, false, true), Programmer::None);
}
