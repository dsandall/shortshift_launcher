//! `shortshift uninstall` (Linux, macOS): remove what shortshift installed, after listing it
//! and asking. Removed: the Docker images it installed (toolchains, add-ons, chip database
//! packages, the shared base, and what older launchers' pins named), the home
//! (`~/.shortshift`: pins, records, chip databases, the image cache), the PATH lines
//! install.sh added, the `ss` link and the launcher itself. From the home only what the
//! launcher owns goes (its state folders and the files it unpacked); the folder itself is
//! removed only when nothing else is left in it. Left alone: Docker and the
//! docker group (other software may use them), and the user's projects. Programs
//! `shortshift setup` recorded installing (VS Code, Surfer) are asked about one by one.
//!
//! On Windows, shortshift.exe uninstalls (it removes the WSL distribution, which holds all of
//! the above).

use crate::images;
use crate::{ShortshiftHome, image_tarball, release, update};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The comment install.sh writes above each PATH line it adds.
pub const INSTALLER_MARK: &str = "# added by the shortshift installer";

/// `text` without install.sh's PATH lines (the mark, the line after it, and the blank line
/// install.sh put before the mark); `None` when there are none.
pub fn strip_installer_lines(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    let mut found = false;
    while i < lines.len() {
        if lines[i].trim_end() == INSTALLER_MARK {
            found = true;
            if out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            i += 2; // the mark and its line
            continue;
        }
        out.push(lines[i]);
        i += 1;
    }
    found.then(|| out.concat())
}

/// Tags a local shortshift build leaves (`--build-image`, chipdb builds): `repo:tag` lines.
pub fn is_local_build_tag(repo_tag: &str) -> bool {
    let (repo, tag) = repo_tag.rsplit_once(':').unwrap_or((repo_tag, ""));
    repo == "shortshift-chipdb" || repo == "shortshift-chipdb-gen" || (repo.starts_with("shortshift-") && tag == "local")
}

/// The image names to remove: every ref the pins (current and superseded) name, the install
/// records' IDs, and local build tags; deduplicated, in that order. Pure.
pub fn image_names(pin_refs: &[String], superseded: &[String], record_ids: &[String], local_tags: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    pin_refs
        .iter()
        .chain(superseded)
        .chain(local_tags)
        .chain(record_ids)
        .filter(|n| !n.is_empty() && seen.insert(n.to_string()))
        .cloned()
        .collect()
}

/// Where `shortshift setup` (Linux, macOS) records the programs it installed itself, one key
/// per line (the Windows exe's keys). Read before the home is removed.
pub fn setup_record(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("manager/setup-installed.txt")
}

/// Where setup unpacks the Surfer app (it goes with the home); setup links `surfer` to it
/// beside the launcher.
pub fn surfer_dir(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("tools/surfer")
}

/// The `surfer` link beside the launcher, when it is a symlink into `surfer_dir`.
fn surfer_link(exe: &Path, surfer_dir: &Path) -> Option<PathBuf> {
    let l = exe.parent()?.join("surfer");
    let target = fs::read_link(&l).ok()?;
    let target = if target.is_absolute() { target } else { l.parent()?.join(target) };
    // lexically: `bin/../home/tools/surfer/surfer` is inside `home/tools/surfer`
    let mut norm = PathBuf::new();
    for c in target.components() {
        match c {
            std::path::Component::ParentDir => {
                norm.pop();
            }
            std::path::Component::CurDir => {}
            other => norm.push(other),
        }
    }
    norm.starts_with(surfer_dir).then_some(l)
}

/// A program setup installed, as its record key names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Vscode,
    Codium,
    SurferExtension,
    SurferApp,
}

impl Extra {
    pub fn label(self) -> &'static str {
        match self {
            Extra::Vscode => "Visual Studio Code",
            Extra::Codium => "VSCodium",
            Extra::SurferExtension => "Surfer's editor extension",
            Extra::SurferApp => "the Surfer waveform viewer",
        }
    }
}

/// The record's keys this launcher knows how to undo (others are left alone).
pub fn parse_setup_record(text: &str) -> Vec<Extra> {
    let mut v = Vec::new();
    for l in text.lines() {
        let e = match l.trim() {
            "vscode" => Extra::Vscode,
            "vscodium" => Extra::Codium,
            "surfer-extension" => Extra::SurferExtension,
            "surfer-app" => Extra::SurferApp,
            _ => continue,
        };
        if !v.contains(&e) {
            v.push(e);
        }
    }
    v
}

/// The command that undoes `e` on `os` (apt on Debian, AUR on Arch, brew on macOS).
/// `None` for the Surfer app: it lives in the home and goes with it. VS Code's removal takes
/// its extensions along.
pub fn undo_command(e: Extra, os: &str) -> Option<Vec<&'static str>> {
    match (e, os) {
        (Extra::Vscode, "arch") => Some(vec!["paru", "-R", "visual-studio-code-bin"]),
        (Extra::Codium, "arch") => Some(vec!["paru", "-R", "vscodium-bin"]),
        (Extra::Vscode, "macos") => Some(vec!["brew", "uninstall", "--cask", "visual-studio-code"]),
        (Extra::Vscode, _) => Some(vec!["sudo", "apt", "remove", "-y", "code"]),
        (Extra::Codium, "macos") => Some(vec!["brew", "uninstall", "--cask", "vscodium"]),
        (Extra::Codium, _) => Some(vec!["sudo", "apt", "remove", "-y", "codium"]),
        (Extra::SurferExtension, _) => Some(vec!["code", "--uninstall-extension", "surfer-project.surfer"]),
        (Extra::SurferApp, _) => None,
    }
}

/// Files the launcher or the user's setup may write beside the unpacked ones: still ours.
const OWNED_EXTRA_FILES: [&str; 2] = [images::LOCAL_PINS, "modules/vivado/config.mk"];

/// The paths uninstall removes from the home at `root`: the state entries, then every
/// unpacked file (`share`, relative paths) and extra file, those that exist. Every one is
/// `root` joined with a plain relative path, so nothing outside `root` is named.
pub fn owned_paths(root: &Path, share: &[&str]) -> Vec<PathBuf> {
    let plain = |rel: &str| {
        let p = Path::new(rel);
        p.is_relative() && p.components().all(|c| matches!(c, std::path::Component::Normal(_)))
    };
    crate::STATE_ENTRIES
        .iter()
        .chain(share)
        .chain(OWNED_EXTRA_FILES.iter())
        .filter(|rel| plain(rel))
        .map(|rel| root.join(rel))
        .filter(|p| fs::symlink_metadata(p).is_ok())
        .collect()
}

/// Remove `owned_paths(root, share)`, then the folders the unpacked files were in once
/// empty (deepest first), then `root` if empty. Returns what is left at the top of `root`
/// (other software's or the user's files) and what could not be removed.
pub fn remove_owned(root: &Path, share: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut failed = Vec::new();
    for p in owned_paths(root, share) {
        debug_assert!(p.starts_with(root));
        let is_dir = fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
        let r = if is_dir { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
        if let Err(e) = r {
            failed.push(format!("{}: {e}", p.display()));
        }
    }
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for rel in share.iter().chain(OWNED_EXTRA_FILES.iter()) {
        let mut d = Path::new(rel).parent();
        while let Some(x) = d.filter(|x| !x.as_os_str().is_empty()) {
            dirs.insert(root.join(x));
            d = x.parent();
        }
    }
    // deepest first: a longer path sorts after its parent
    let mut dirs: Vec<PathBuf> = dirs.into_iter().collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(d); // only succeeds when empty
    }
    let mut left: Vec<String> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    if left.is_empty()
        && root.exists()
        && let Err(e) = fs::remove_dir(root)
    {
        failed.push(format!("{}: {e}", root.display()));
    }
    (left, failed)
}

fn share_paths() -> Vec<&'static str> {
    crate::share::SHARE.iter().map(|(rel, _, _)| *rel).collect()
}

/// Shell startup files install.sh may have added a PATH line to.
fn rc_files(home_dir: &Path) -> Vec<PathBuf> {
    [".bashrc", ".zshrc", ".profile", ".bash_profile", ".config/fish/conf.d/shortshift.fish"]
        .iter()
        .map(|f| home_dir.join(f))
        .filter(|p| fs::read_to_string(p).is_ok_and(|t| t.contains(INSTALLER_MARK)))
        .collect()
}

fn dir_size(p: &Path) -> u64 {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::read_dir(p).into_iter().flatten().flatten().map(|e| dir_size(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn human(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{} MiB", n >> 20)
    } else {
        format!("{} KiB", n.div_ceil(1024))
    }
}

/// The `ss` link beside the launcher, when it points at it.
fn ss_link(exe: &Path) -> Option<PathBuf> {
    let link = exe.parent()?.join("ss");
    let meta = fs::symlink_metadata(&link).ok()?;
    (meta.file_type().is_symlink() && link.canonicalize().ok()? == exe).then_some(link)
}

fn ask(q: &str, yes: bool) -> Result<bool, String> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err("nothing removed: pass --yes to uninstall without a question".into());
    }
    print!("{q} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    Ok(line.trim().to_ascii_lowercase().starts_with('y'))
}

pub fn run(home: &ShortshiftHome, yes: bool, keep_images: bool) -> Result<(), String> {
    if home.is_checkout() {
        update::refuse_foreign_checkout(home, "uninstall")?;
        return Err(format!(
            "{} is a git checkout (developer mode); remove it and its images yourself",
            home.root.display()
        ));
    }
    if std::env::var("WSL_DISTRO_NAME").is_ok_and(|d| d == "shortshift") {
        return Err("this Linux system belongs to shortshift.exe: run `shortshift uninstall` in a Windows \
                    terminal (PowerShell); it removes this whole Linux system"
            .into());
    }
    let exe = release::current_exe()?;
    let link = ss_link(&exe);
    let user_home = std::env::var_os("HOME").map(PathBuf::from).ok_or("HOME is not set")?;
    let rcs = rc_files(&user_home);
    let os = std::env::consts::OS;
    // read before anything is removed: the record and Surfer live in the home
    let extras = parse_setup_record(&fs::read_to_string(setup_record(home)).unwrap_or_default());
    let surfer = surfer_link(&exe, &surfer_dir(home));
    // asked one by one; the Surfer app goes with the home either way
    let optional: Vec<Extra> = extras.iter().copied().filter(|e| undo_command(*e, os).is_some()).collect();

    // images: present in docker, by name
    let docker_up = Command::new("docker").args(["info"]).output().is_ok_and(|o| o.status.success());
    if !docker_up && !keep_images {
        return Err("Docker is not running, so shortshift's images cannot be removed. \
                    Start Docker, then run `shortshift uninstall` again. \
                    To leave the images installed, use `--keep-images`."
            .into());
    }
    let mut imgs: Vec<(String, String)> = Vec::new(); // (name, id)
    if docker_up && !keep_images {
        let pins = images::pins(home).unwrap_or_default();
        let refs: Vec<String> = pins.values().map(|p| p.reference.clone()).collect();
        let superseded: Vec<String> = fs::read_to_string(update::superseded_file(home))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
        let mut ids = Vec::new();
        for t in [crate::toolchain_stubs::Toolchains::Opensstore, crate::toolchain_stubs::Toolchains::Openxc7] {
            if let Ok(Some(r)) = images::installed(home, t) {
                ids.push(r.image_id);
            }
        }
        for k in images::ADDONS {
            if let Ok(Some(r)) = images::addon_installed(home, k) {
                ids.push(r.image_id);
            }
        }
        let local: Vec<String> = Command::new("docker")
            .args(["image", "ls", "--format", "{{.Repository}}:{{.Tag}}"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| is_local_build_tag(l)).map(str::to_string).collect())
            .unwrap_or_default();
        let mut seen_ids = BTreeSet::new();
        for n in image_names(&refs, &superseded, &ids, &local) {
            if let Some(id) = image_tarball::inspect_id(&n) {
                // a record's ID that a ref already covers is listed once
                if n.starts_with("sha256:") && seen_ids.contains(&id) {
                    continue;
                }
                seen_ids.insert(id.clone());
                imgs.push((n, id));
            }
        }
    }

    println!("shortshift uninstall removes:");
    if !imgs.is_empty() {
        println!("  Docker images:");
        for (n, id) in &imgs {
            println!("    {n} ({})", id.trim_start_matches("sha256:").get(..12).unwrap_or(id));
        }
    } else if keep_images {
        println!("  (Docker images left in place: --keep-images)");
    }
    let owned = owned_paths(&home.root, &share_paths());
    let foreign = home.foreign_entries();
    if !owned.is_empty() {
        let size: u64 = owned.iter().map(|p| dir_size(p)).sum();
        println!("  shortshift's files in {} ({}):", home.root.display(), human(size));
        for name in crate::STATE_ENTRIES {
            let p = home.root.join(name);
            if p.exists() {
                println!("    {:<20} {}", name, human(dir_size(&p)));
            }
        }
        println!("    {:<20} files used to build designs, install tools and provide examples", "support files");
    }
    for rc in &rcs {
        println!("  the PATH line install.sh added to {}", rc.display());
    }
    if let Some(l) = &link {
        println!("  {}", l.display());
    }
    if let Some(l) = &surfer {
        println!("  {} (the Surfer app setup installed; it is in the home)", l.display());
    }
    println!("  {} (this launcher)", exe.display());
    println!("Left in place: Docker and your docker group membership (other software may use them),");
    println!("and your projects (e.g. ~/ss-examples).");
    if !foreign.is_empty() {
        println!("Also left in place in {}: {} (not shortshift's)", home.root.display(), foreign.join(", "));
    }
    if !optional.is_empty() {
        let names: Vec<&str> = optional.iter().map(|e| e.label()).collect();
        println!("`shortshift setup` also installed: {} (asked about one by one next)", names.join(", "));
    }
    if !ask("Remove all of this?", yes)? {
        println!("nothing removed");
        return Ok(());
    }
    // the programs setup installed: each its own question, default no; --yes keeps them
    let mut drop_extras = Vec::new();
    for e in &optional {
        if yes {
            println!("Also remove {}? [no: --yes keeps it]", e.label());
        } else if ask(&format!("Also remove {} (setup installed it)?", e.label()), false)? {
            drop_extras.push(*e);
        }
    }

    let mut failed = Vec::new();
    // setup's programs first: their record and Surfer are in the home removed below
    let vscode_going = drop_extras.contains(&Extra::Vscode) || drop_extras.contains(&Extra::Codium);
    let arch = crate::setup::Os::from_platform(os, &fs::read_to_string("/etc/os-release").unwrap_or_default())
        == crate::setup::Os::Arch;
    for e in &drop_extras {
        let Some(mut cmd) = undo_command(*e, if arch { "arch" } else { os }) else { continue };
        if arch && matches!(e, Extra::Vscode | Extra::Codium) {
            cmd[0] = ["paru", "yay"].into_iter().find(|h| crate::setup::on_path(h).is_some()).unwrap_or("paru");
            println!("To remove {}, run `{}` in a terminal.", e.label(), cmd.join(" "));
            continue;
        }
        // removing VS Code takes its extensions along
        if *e == Extra::SurferExtension && vscode_going {
            continue;
        }
        println!("$ {}", cmd.join(" "));
        match Command::new(cmd[0]).args(&cmd[1..]).status() {
            Ok(s) if s.success() => println!("removed {}", e.label()),
            Ok(s) => failed.push(format!("{}: `{}` failed ({s})", e.label(), cmd.join(" "))),
            Err(err) => failed.push(format!("{}: cannot run {}: {err}", e.label(), cmd[0])),
        }
    }
    if let Some(l) = &surfer
        && let Err(e) = fs::remove_file(l)
    {
        failed.push(format!("{}: {e}", l.display()));
    }
    for (n, _) in &imgs {
        let ok = Command::new("docker").args(["image", "rm", n]).output().is_ok_and(|o| o.status.success());
        // a ref already removed with an earlier name is fine
        if !ok && image_tarball::inspect_id(n).is_some() {
            failed.push(format!("docker image {n} (in use by a container? `docker image rm {n}`)"));
        }
    }
    if home.root.exists() {
        let (_left, home_failed) = remove_owned(&home.root, &share_paths());
        failed.extend(home_failed);
    }
    for rc in &rcs {
        let r = fs::read_to_string(rc).map_err(|e| e.to_string()).and_then(|t| match strip_installer_lines(&t) {
            // fish's file is install.sh's alone
            Some(rest) if rest.trim().is_empty() && rc.extension().is_some_and(|x| x == "fish") => {
                fs::remove_file(rc).map_err(|e| e.to_string())
            }
            Some(rest) => fs::write(rc, rest).map_err(|e| e.to_string()),
            None => Ok(()),
        });
        if let Err(e) = r {
            failed.push(format!("{}: {e}", rc.display()));
        }
    }
    for p in link.iter().chain([&exe]) {
        if let Err(e) = fs::remove_file(p) {
            failed.push(format!("{}: {e}", p.display()));
        }
    }
    if failed.is_empty() {
        println!("shortshift is uninstalled. Docker stays; remove it with your package manager if nothing else needs it.");
        Ok(())
    } else {
        Err(format!("uninstalled, except:\n  {}", failed.join("\n  ")))
    }
}

#[cfg(test)]
#[path = "tests/uninstall_tests.rs"]
mod tests;
