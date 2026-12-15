use super::*;
use std::fs;

struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "shortshift-vivado-test-{}-{stamp}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn exe(&self, relative: &str) -> PathBuf {
        let p = self.0.join(relative);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        // If detection ever executes this instead of inspecting it, the sentinel fails.
        fs::write(
            &p,
            format!(
                "#!/bin/sh\ntouch '{}'\nexit 99\n",
                self.0.join("EXECUTED").display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p.canonicalize().unwrap()
    }
    fn search(&self, host: Host) -> Search {
        Search {
            host,
            override_path: None,
            path_dirs: vec![],
            roots: vec![self.0.clone()],
        }
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn missing_is_reported_without_creating_any_files() {
    let t = Tree::new();
    assert!(t.search(Host::Linux).discover().is_empty());
    assert_eq!(status(None), "not found · get it from AMD");
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
}

#[test]
fn linux_versions_sort_numerically_across_both_layouts() {
    let t = Tree::new();
    t.exe("Vivado/2024.2/bin/vivado");
    t.exe("2025.2/Vivado/bin/vivado");
    let newest = t.exe("2025.10/Vivado/bin/vivado");
    let found = t.search(Host::Linux).discover();
    assert_eq!(
        found.iter().map(|v| v.version.as_str()).collect::<Vec<_>>(),
        ["2025.10", "2025.2", "2024.2"]
    );
    assert_eq!(found[0].path, newest);
    assert!(found.iter().all(|v| v.usable_from_builds));
    assert_eq!(
        status(found.first()),
        "detected 2025.10 (not installed by shortshift)"
    );
    assert!(
        !t.0.join("EXECUTED").exists(),
        "no subprocesses/downloads during detection"
    );
}

#[test]
fn windows_amd_xilinx_and_2025_layouts_are_never_wsl_usable() {
    let t = Tree::new();
    t.exe("Xilinx/Vivado/2023.2/bin/vivado.bat");
    t.exe("AMD/Vivado/2024.2/bin/vivado.bat");
    let newest = t.exe("AMD/2025.2/Vivado/bin/vivado.bat");
    let mut s = t.search(Host::Windows);
    s.roots = vec![t.0.join("AMD"), t.0.join("Xilinx")];
    let found = s.discover();
    assert_eq!(
        found.iter().map(|v| v.version.as_str()).collect::<Vec<_>>(),
        ["2025.2", "2024.2", "2023.2"]
    );
    assert_eq!(found[0].path, newest);
    assert!(found.iter().all(|v| !v.usable_from_builds));
    assert!(!t.0.join("EXECUTED").exists());
}

#[test]
fn valid_vivado_bin_override_wins_and_duplicates_are_removed() {
    let t = Tree::new();
    let old = t.exe("Vivado/2022.1/bin/vivado");
    t.exe("Vivado/2025.1/bin/vivado");
    let mut s = t.search(Host::Linux);
    s.override_path = Some(old.clone());
    s.path_dirs = vec![old.parent().unwrap().to_owned()];
    let found = s.discover();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].version, "2022.1");
    assert_eq!(found[0].path, old);
}

#[test]
fn invalid_overrides_and_nonfiles_fall_back_to_path() {
    let t = Tree::new();
    let p = t.exe("custom/2025.1/bin/vivado");
    let mut s = t.search(Host::Linux);
    s.roots.clear();
    s.path_dirs = vec![p.parent().unwrap().to_owned()];
    for invalid in [t.0.join("missing"), t.0.clone(), PathBuf::new()] {
        s.override_path = Some(invalid);
        assert_eq!(s.discover()[0].path, p);
    }
    s.path_dirs.clear();
    assert!(s.discover().is_empty());
}

#[test]
fn unversioned_custom_override_reports_unknown_without_running_it() {
    let t = Tree::new();
    let p = t.exe("custom/bin/vivado");
    let mut s = t.search(Host::Linux);
    s.override_path = Some(p.clone());
    let found = s.discover();
    assert_eq!(found[0].version, "unknown");
    assert_eq!(found[0].path, p);
    assert!(!t.0.join("EXECUTED").exists());
}

#[cfg(unix)]
#[test]
fn path_symlinks_find_the_version_and_nonexecutable_files_are_rejected() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let t = Tree::new();
    let p = t.exe("Vivado/2025.2/bin/vivado");
    let link_dir = t.0.join("path");
    fs::create_dir_all(&link_dir).unwrap();
    symlink(&p, link_dir.join("vivado")).unwrap();
    let mut s = t.search(Host::Linux);
    s.path_dirs = vec![link_dir];
    assert_eq!(s.discover().len(), 1);
    assert_eq!(s.discover()[0].version, "2025.2");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(s.discover().is_empty());
}

#[test]
fn multiple_vendor_roots_include_home_installations() {
    let t = Tree::new();
    t.exe("tools/Xilinx/Vivado/2023.2/bin/vivado");
    t.exe("opt/Xilinx/Vivado/2024.1/bin/vivado");
    let p = t.exe("home/Xilinx/2025.2/Vivado/bin/vivado");
    let mut s = t.search(Host::Linux);
    s.roots = ["tools/Xilinx", "opt/Xilinx", "home/Xilinx"]
        .map(|r| t.0.join(r))
        .into();
    let found = s.discover();
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].path, p);
}
