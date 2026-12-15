use super::*;

#[test]
fn cpuinfo_model_reads_x86_and_arm_keys() {
    let x86 = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 5 5600X 6-Core Processor\n";
    assert_eq!(cpuinfo_model(x86).as_deref(), Some("AMD Ryzen 5 5600X 6-Core Processor"));
    let arm = "processor\t: 0\nBogoMIPS\t: 108.00\nModel\t\t: Raspberry Pi 5 Model B Rev 1.0\n";
    assert_eq!(cpuinfo_model(arm).as_deref(), Some("Raspberry Pi 5 Model B Rev 1.0"));
    assert_eq!(cpuinfo_model("processor\t: 0\nmodel name\t:\n"), None);
}

#[test]
fn meminfo_total_is_bytes() {
    let m = "MemTotal:       65536000 kB\nMemFree:        1000 kB\n";
    assert_eq!(meminfo_total_bytes(m), Some(65536000 * 1024));
    assert_eq!(meminfo_total_bytes("MemFree: 1 kB\n"), None);
}

#[test]
fn os_release_pretty_strips_quotes() {
    let r = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n";
    assert_eq!(os_release_pretty(r).as_deref(), Some("Arch Linux"));
    assert_eq!(os_release_pretty("ID=arch\n"), None);
}

#[test]
fn wsl_kernel_detected() {
    assert!(is_wsl_kernel("5.15.167.4-microsoft-standard-WSL2"));
    assert!(!is_wsl_kernel("7.3.5-zen1-1-zen"));
}

#[test]
fn profile_has_every_field_and_no_hostname() {
    let p = machine_profile();
    for k in ["schema", "os", "arch", "distro", "wsl", "kernel", "cpu", "logical_cpus", "mem_bytes"] {
        assert!(p.get(k).is_some(), "missing {k}");
    }
    assert!(p.get("host").is_none() && p.get("hostname").is_none());
}
