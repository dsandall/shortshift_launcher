//! `shortshift update`: bring the launcher and what it installed up to the pins of a release.
//!
//! Two halves:
//! 1. **The launcher** ([`run`]): download the release's binary for this machine (latest, or
//!    `--version X` for a rollback), check it, replace this one, and hand over to it with
//!    `update --repin-only`, so the rest runs with the new version's pins.
//! 2. **The repin** ([`repin`]): compare every install record (toolchain images, add-ons,
//!    chip databases) with the current pins ([`plan`], pure), reinstall what moved, then
//!    remove what the old pins named and nothing uses any more: old images, image-cache
//!    files, chipdb families. Prints what changed; `--check` stops after the plan.
//!
//! A home that is a git checkout is a developer's: it updates from git ([`checkout`]).
//! The Windows front end runs its own half 1 (shortshift.exe) and forwards
//! `update --repin-only` into WSL.

use crate::chipdb::{self, Family, Package};
use crate::images::{self, ImagePin, InstallHow, InstalledImage};
use crate::release::{self, Release, Version};
use crate::toolchain_stubs::Toolchains;
use crate::{ShortshiftHome, image_tarball};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Something the launcher installed.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Toolchain(Toolchains),
    Addon(String),
    Chipdb(Package),
    /// A chipdb family directory a previous launcher used (`chipdb/hb-…`), and the dies in it.
    OldChipdbFamily { dir: String, dies: Vec<String> },
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            What::Toolchain(t) => write!(f, "toolchain {t}"),
            What::Addon(k) => write!(f, "add-on {k}"),
            What::Chipdb(p) => write!(f, "{}", p.name),
            What::OldChipdbFamily { dir, .. } => write!(f, "chip databases in chipdb/{dir}"),
        }
    }
}

/// What the install record says.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Image(InstalledImage),
    /// A chip database package: the published id (tarball sha256 or registry digest) it was
    /// installed from, when recorded (`<die>.from`, written since update exists).
    Package { from: Option<String> },
    /// A developer source install (`install opensstore --source`).
    Source,
    /// Nothing reads it any more.
    Orphan,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub what: What,
    /// Its pin in modules/images.toml.
    pub key: String,
    pub state: State,
}

/// Why something is reinstalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The pin names other content than what is installed.
    Moved,
    /// A package installed before records existed: cheap to fetch again, so it is.
    Unrecorded,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Keep,
    /// Install from the current pin; then remove `old_image` (when any) unless still in use.
    Reinstall { old_image: Option<String>, reason: Reason },
    /// Install packages of the current family in place of an old family's.
    Replace { install: Vec<Package> },
    /// Needs a person: the text says what to run.
    Manual(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub item: Item,
    pub action: Action,
}

/// The id a pin publishes for `arch`: its tarball's sha256, else its registry digest.
pub fn published_id(p: &ImagePin, arch: &str) -> Option<String> {
    p.tarball
        .get(arch)
        .map(|t| t.sha256.clone())
        .or_else(|| (!p.digest.is_empty()).then(|| p.digest.clone()))
}

fn prepackaged_for(p: &ImagePin, arch: &str) -> bool {
    p.tarball.contains_key(arch) || !p.digest.is_empty()
}

/// Whether an installed image is what pin `p` names on `arch`. A local `--build-image`
/// install of the same `ref` counts as current: there is nothing to compare it with.
pub fn image_current(rec: &InstalledImage, p: &ImagePin, arch: &str) -> bool {
    if p.tarball.get(arch).is_some_and(|t| t.accepts(&rec.image_id)) {
        return true;
    }
    match rec.how {
        InstallHow::Tarball => false,
        InstallHow::Pull => !p.tarball.contains_key(arch) && !p.digest.is_empty() && rec.digest == p.digest,
        InstallHow::Build => rec.reference == p.reference,
    }
}

fn rebuild_cmd(what: &What) -> String {
    match what {
        What::Toolchain(Toolchains::Opensstore) => {
            "remove ~/.shortshift/manager/opensstore, then `shortshift install opensstore --build-image`".into()
        }
        What::Toolchain(t) => format!("remove ~/.shortshift/manager/{t}, then `shortshift install {t} --build-image`"),
        What::Addon(k) => format!("`shortshift addon uninstall {k}` then `shortshift addon install {k} --build-image`"),
        What::Chipdb(p) => format!("`shortshift addon install {}`", p.name),
        What::OldChipdbFamily { .. } => String::new(),
    }
}

/// The plan: one step per item, from the install records and the current pins. Pure.
pub fn plan(items: &[Item], pins: &BTreeMap<String, ImagePin>, arch: &str) -> Vec<Step> {
    items
        .iter()
        .map(|item| {
            let action = match (&item.state, &item.what) {
                (State::Source, _) => Action::Manual(
                    "a developer source install: update its checkout (modules/opensstore) and rebuild".into(),
                ),
                (State::Orphan, What::OldChipdbFamily { dies, .. }) => {
                    let current = chipdb::packages_from(pins);
                    let install = dies
                        .iter()
                        .filter_map(|d| {
                            current
                                .iter()
                                .find(|p| p.family == Family::Himbaechel && &p.stem == d && p.prepackaged)
                                .cloned()
                        })
                        .collect();
                    Action::Replace { install }
                }
                (State::Orphan, _) => Action::Keep,
                (State::Image(rec), what) => match pins.get(&item.key) {
                    None => Action::Manual(format!(
                        "this version no longer pins [{}]; it keeps working as installed",
                        item.key
                    )),
                    Some(p) if image_current(rec, p, arch) => Action::Keep,
                    Some(p) if prepackaged_for(p, arch) => {
                        Action::Reinstall { old_image: Some(rec.image_id.clone()), reason: Reason::Moved }
                    }
                    Some(p) => Action::Manual(format!(
                        "its pin moved to {} and nothing is published for {arch}: {}",
                        p.reference,
                        rebuild_cmd(what)
                    )),
                },
                (State::Package { from }, _) => match pins.get(&item.key).and_then(|p| published_id(p, arch)) {
                    // only built locally: nothing published to compare with
                    None => Action::Keep,
                    Some(id) if from.as_deref() == Some(&id) => Action::Keep,
                    Some(_) => Action::Reinstall {
                        old_image: None,
                        reason: if from.is_some() { Reason::Moved } else { Reason::Unrecorded },
                    },
                },
            };
            Step { item: item.clone(), action }
        })
        .collect()
}

/// Steps that leave the machine behind its pins: what `doctor` flags.
pub fn behind(steps: &[Step]) -> Vec<&Step> {
    steps
        .iter()
        .filter(|s| match &s.action {
            Action::Reinstall { reason, .. } => *reason == Reason::Moved,
            Action::Replace { .. } => true,
            Action::Manual(_) => !matches!(s.item.state, State::Source),
            Action::Keep => false,
        })
        .collect()
}

/// The `ref`s an images.toml names (any key; unknown fields are fine).
pub fn pin_refs(text: &str) -> BTreeSet<String> {
    let Ok(t) = text.parse::<toml::Table>() else { return BTreeSet::new() };
    t.values()
        .filter_map(|v| v.get("ref").and_then(|r| r.as_str()).map(str::to_string))
        .collect()
}

/// Refs the old pins named that the new ones do not: images a launcher upgrade left behind.
pub fn superseded_refs(old_pins: &str, new_pins: &str) -> Vec<String> {
    let new = pin_refs(new_pins);
    pin_refs(old_pins).into_iter().filter(|r| !new.contains(r)).collect()
}

/// Where a launcher upgrade lists the old pins' refs until `update` removes them.
pub fn superseded_file(home: &ShortshiftHome) -> PathBuf {
    home.state_root().join("manager/superseded-refs")
}

/// Called when the launcher replaces the home's modules/images.toml: remember the refs the
/// old file named and the new one does not.
pub fn note_superseded(home: &ShortshiftHome, old_pins: &str, new_pins: &str) {
    let gone = superseded_refs(old_pins, new_pins);
    if gone.is_empty() {
        return;
    }
    let path = superseded_file(home);
    let mut all: BTreeSet<String> =
        fs::read_to_string(&path).unwrap_or_default().lines().map(str::to_string).collect();
    all.extend(gone);
    let text: String = all.into_iter().filter(|l| !l.is_empty()).map(|l| l + "\n").collect();
    let _ = fs::create_dir_all(path.parent().unwrap());
    let _ = fs::write(&path, text);
}

/// Image-cache files no pin names (any architecture): downloads of superseded versions.
pub fn stale_cache_files(files: &[String], pins: &BTreeMap<String, ImagePin>) -> Vec<String> {
    let named: BTreeSet<&str> =
        pins.values().flat_map(|p| p.tarball.values().map(|t| t.file.as_str())).collect();
    files
        .iter()
        .filter(|f| {
            let base = f.strip_suffix(".part").unwrap_or(f);
            base.ends_with(".tar.zst") && !named.contains(base)
        })
        .cloned()
        .collect()
}

/// A chipdb package's record of what it was installed from.
pub fn package_record(home: &ShortshiftHome, p: &Package) -> PathBuf {
    chipdb::family_dir(home, p.family).join(format!("{}.from", p.stem))
}

/// Everything the home has installed, as items for [`plan`].
pub fn installed_items(home: &ShortshiftHome) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for t in [Toolchains::Opensstore, Toolchains::Openxc7] {
        if let Some(rec) = images::installed(home, t)? {
            let key = match t {
                Toolchains::Opensstore => crate::opensstore_driver::Engine::installed(home)?.image_key().to_string(),
                _ => t.to_string(),
            };
            items.push(Item { what: What::Toolchain(t), key, state: State::Image(rec) });
        } else if home.install_marker(t).is_file() {
            items.push(Item { what: What::Toolchain(t), key: t.to_string(), state: State::Source });
        }
    }
    for k in images::ADDONS {
        if let Some(rec) = images::addon_installed(home, k)? {
            items.push(Item { what: What::Addon(k.to_string()), key: k.to_string(), state: State::Image(rec) });
        }
    }
    for p in chipdb::packages(home)? {
        if chipdb::package_installed(home, &p) {
            let from = fs::read_to_string(package_record(home, &p)).ok().map(|s| s.trim().to_string());
            let key = format!("chipdb-{}", chipdb::package_key(&p.stem, p.family));
            items.push(Item { what: What::Chipdb(p), key, state: State::Package { from } });
        }
    }
    for dir in old_families(home) {
        let dies = fs::read_dir(chipdb::dir(home).join(&dir))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".bin").map(str::to_string))
            .collect();
        items.push(Item { what: What::OldChipdbFamily { dir, dies }, key: String::new(), state: State::Orphan });
    }
    Ok(items)
}

/// himbaechel family directories other than this launcher's.
fn old_families(home: &ShortshiftHome) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(chipdb::dir(home))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with("hb-") && n != chipdb::HIMBAECHEL_FAMILY)
        .collect();
    v.sort();
    v
}

/// What the current pins say about this home, without changing anything (for doctor).
pub fn local_plan(home: &ShortshiftHome) -> Result<Vec<Step>, String> {
    let pins = images::pins(home)?;
    let items = installed_items(home)?;
    // docker is asked only when something has tarballs to choose between
    let arch = if items.iter().any(|i| matches!(i.state, State::Image(_) | State::Package { .. })) {
        image_tarball::docker_arch()
    } else {
        String::new()
    };
    Ok(plan(&items, &pins, &arch))
}

/// `shortshift update`'s options.
pub struct Options {
    pub check: bool,
    pub version: Option<Version>,
    pub yes: bool,
    pub repin_only: bool,
}

/// Inside the WSL distribution shortshift.exe set up, its launcher is shortshift.exe's to
/// replace (it copies its embedded one in).
fn managed_by_windows() -> bool {
    std::env::var("WSL_DISTRO_NAME").is_ok_and(|d| d == "shortshift")
        && release::current_exe().is_ok_and(|p| p == Path::new("/usr/local/bin/shortshift"))
}

/// Whether `git remote -v` output names this repository (shortshift_launcher), any host or
/// protocol. Pure.
pub fn is_shortshift_remote(remotes: &str) -> bool {
    remotes.split_whitespace().any(|w| {
        let w = w.trim_end_matches('/').trim_end_matches(".git");
        w.rsplit(['/', ':']).next() == Some("shortshift_launcher")
    })
}

/// A git checkout home must be a checkout of this repository: another project's checkout
/// at the home path (e.g. an older checkout at ~/.shortshift) is never pulled, repinned
/// or removed.
pub fn refuse_foreign_checkout(home: &ShortshiftHome, what: &str) -> Result<(), String> {
    let remotes = Command::new("git")
        .arg("-C")
        .arg(&home.root)
        .args(["remote", "-v"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if is_shortshift_remote(&remotes) {
        return Ok(());
    }
    Err(format!(
        "{} is a git checkout of another project, not shortshift: `shortshift {what}` leaves it \
         alone. Move it away (or set SHORTSHIFT_HOME to another folder) and run this again",
        home.root.display()
    ))
}

pub fn run(home: &ShortshiftHome, o: &Options) -> Result<(), String> {
    if home.is_checkout() {
        refuse_foreign_checkout(home, "update")?;
        return checkout(home, o);
    }
    if o.repin_only {
        return repin(home, o.check);
    }
    let cur = Version::current();
    let rel = Release::from_env();
    let (want, which) = match &o.version {
        Some(v) => (v.clone(), "requested"),
        None => (rel.latest()?, "latest"),
    };
    println!("shortshift {cur} is installed; {which}: {want}");
    if want == cur {
        println!("the launcher is up to date");
        return repin(home, o.check);
    }
    if o.check {
        let dir = if want > cur { "update" } else { "change" };
        println!("`shortshift update{}` would {dir} the launcher to {want}", version_flag(o));
        match rel.pins_text(&want) {
            Some(text) => {
                let pins = images::parse_pins(&text)?;
                let arch = image_tarball::docker_arch();
                print_plan(&plan(&installed_items(home)?, &pins, &arch), true);
            }
            None => println!("Toolchain changes can be checked after installing this launcher version."),
        }
        return Ok(());
    }
    if managed_by_windows() {
        // shortshift.exe carries this launcher and updates both: run its update (it replaces
        // this file by rename, so the running copy is safe)
        let Some(exe) = crate::flash::windows_exe(Path::new(crate::flash::WINDOWS_EXE_RECORD)) else {
            return Err("this Linux system's shortshift belongs to shortshift.exe: run `shortshift update` \
                        in a Windows terminal (PowerShell), which updates both"
                .into());
        };
        println!("updating through Windows (shortshift.exe updates this Linux system's shortshift too)");
        let mut c = Command::new(&exe);
        c.arg("update").args(["--version", &want.to_string()]);
        if o.yes {
            c.arg("--yes");
        }
        let st = c.status().map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
        return if st.success() { Ok(()) } else { Err(format!("shortshift.exe update failed ({st}); the reason is above")) };
    }
    let target = release::target().ok_or("there is no release launcher for this machine; build it from source")?;
    let exe = release::current_exe()?;
    let tmp = std::env::temp_dir().join(format!("shortshift-update-{}", std::process::id()));
    let r = rel
        .download_launcher(&want, target, &tmp)
        .and_then(|bin| release::replace_exe(&bin, &exe));
    let _ = fs::remove_dir_all(&tmp);
    r?;
    println!("launcher {cur} -> {want} ({})", exe.display());
    // the new launcher repins with its own pins (it unpacks them first)
    let st = Command::new(&exe)
        .args(["update", "--repin-only"])
        .status()
        .map_err(|e| format!("cannot run the new launcher: {e}"))?;
    if !st.success() {
        return Err(format!(
            "the launcher is now {want}, but updating the toolchains failed (above); \
             run `shortshift update` again (a launcher older than `update` itself cannot: \
             reinstall the toolchains with `shortshift install`)"
        ));
    }
    Ok(())
}

fn version_flag(o: &Options) -> String {
    o.version.as_ref().map(|v| format!(" --version {v}")).unwrap_or_default()
}

/// A developer's checkout home: updated from git, never from the release.
fn checkout(home: &ShortshiftHome, o: &Options) -> Result<(), String> {
    let root = home.root.display().to_string();
    println!("{root} is a git checkout (developer mode): it updates from git, not the release.");
    if o.version.is_some() {
        return Err(format!("--version is for installed homes; check out the tag you want in {root}"));
    }
    if o.yes && !o.check && !o.repin_only {
        let dirty = Command::new("git")
            .args(["-C", &root, "status", "--porcelain", "--ignore-submodules=all"])
            .output()
            .map_err(|e| format!("cannot run git: {e}"))?;
        if !dirty.stdout.is_empty() {
            return Err(format!("{root} has uncommitted changes; pull it yourself"));
        }
        let mut c = Command::new("git");
        c.args(["-C", &root, "pull", "--ff-only"]);
        crate::run_checked(c, "git pull --ff-only")?;
        println!("pulled. Rebuild the launcher: cargo build -p shortshift (in {root})");
    } else if !o.repin_only {
        println!("to update: git -C {root} pull --ff-only, then cargo build -p shortshift (or `shortshift update --yes` pulls)");
    }
    repin(home, o.check)
}

fn print_plan(steps: &[Step], check: bool) {
    let mut any = false;
    for s in steps {
        let line = match &s.action {
            Action::Keep => continue,
            Action::Reinstall { reason: Reason::Moved, .. } => format!("{}: a newer build is pinned", s.item.what),
            Action::Reinstall { reason: Reason::Unrecorded, .. } => {
                format!("{}: download again to record its installed version", s.item.what)
            }
            Action::Replace { install } if install.is_empty() => format!("{}: no longer used, removed", s.item.what),
            Action::Replace { install } => format!(
                "{}: replaced by {}",
                s.item.what,
                install.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
            ),
            Action::Manual(m) => format!("{}: {m}", s.item.what),
        };
        if !any {
            println!("{}", if check { "would change:" } else { "changes:" });
            any = true;
        }
        println!("  {line}");
    }
    let kept: Vec<String> =
        steps.iter().filter(|s| s.action == Action::Keep).map(|s| s.item.what.to_string()).collect();
    if !kept.is_empty() {
        println!("up to date: {}", kept.join(", "));
    }
    if !any && kept.is_empty() {
        println!("nothing installed yet (`shortshift install openxc7`)");
    }
}

/// Image IDs the install records name: never removed.
fn in_use(home: &ShortshiftHome) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for t in [Toolchains::Opensstore, Toolchains::Openxc7] {
        if let Ok(Some(r)) = images::installed(home, t) {
            ids.insert(r.image_id);
        }
    }
    for k in images::ADDONS {
        if let Ok(Some(r)) = images::addon_installed(home, k) {
            ids.insert(r.image_id);
        }
    }
    ids
}

/// Remove an image docker has as `name` (a ref or an ID), unless an install record uses it
/// or a current pin names one of its tags. Returns what was removed.
fn remove_image(name: &str, keep_ids: &BTreeSet<String>, current_refs: &BTreeSet<String>) -> Option<String> {
    let id = image_tarball::inspect_id(name)?;
    if keep_ids.contains(&id) {
        return None;
    }
    let tags = Command::new("docker")
        .args(["image", "inspect", "--format", "{{join .RepoTags \" \"}}", &id])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .unwrap_or_default();
    if tags.iter().any(|t| current_refs.contains(t)) {
        return None;
    }
    let mut ok = false;
    for t in &tags {
        ok |= Command::new("docker").args(["image", "rm", t]).output().is_ok_and(|o| o.status.success());
    }
    if image_tarball::inspect_id(&id).is_some() {
        ok = Command::new("docker").args(["image", "rm", &id]).output().is_ok_and(|o| o.status.success());
    }
    ok.then(|| if tags.is_empty() { short(&id) } else { tags.join(", ") })
}

fn short(id: &str) -> String {
    id.trim_start_matches("sha256:").get(..12).unwrap_or(id).to_string()
}

/// Compare the install records with the current pins and bring them in line.
pub fn repin(home: &ShortshiftHome, check: bool) -> Result<(), String> {
    let docker_up = Command::new("docker").args(["info"]).output().is_ok_and(|o| o.status.success());
    if !docker_up {
        return Err("Docker is not running, so the toolchains cannot be checked; start it and run \
                    `shortshift update` again (`shortshift doctor` says how)"
            .into());
    }
    let pins = images::pins(home)?;
    let arch = image_tarball::docker_arch();
    let steps = plan(&installed_items(home)?, &pins, &arch);
    print_plan(&steps, check);
    if check {
        return Ok(());
    }
    let mut failed = Vec::new();
    let mut old_images = Vec::new();
    for s in &steps {
        let r: Result<(), String> = match (&s.action, &s.item.what) {
            (Action::Keep | Action::Manual(_), _) => Ok(()),
            (Action::Reinstall { old_image, .. }, what) => {
                println!("updating {what}");
                old_images.extend(old_image.clone());
                reinstall(home, what)
            }
            (Action::Replace { install }, What::OldChipdbFamily { dir, .. }) => {
                let mut r = Ok(());
                for p in install {
                    println!("installing {}", p.name);
                    if let Err(e) = reinstall(home, &What::Chipdb(p.clone())) {
                        r = Err(e);
                    }
                }
                if r.is_ok() {
                    let d = chipdb::dir(home).join(dir);
                    r = fs::remove_dir_all(&d).map_err(|e| format!("cannot remove {}: {e}", d.display()));
                }
                r
            }
            (Action::Replace { .. }, _) => Ok(()),
        };
        if let Err(e) = r {
            eprintln!("shortshift: {}: {e}", s.item.what);
            failed.push(s.item.what.to_string());
        }
    }
    // what the old pins named and nothing uses now
    let keep = in_use(home);
    let current: BTreeSet<String> = pins.values().map(|p| p.reference.clone()).collect();
    let sup_path = superseded_file(home);
    let superseded: Vec<String> =
        fs::read_to_string(&sup_path).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    let mut removed = Vec::new();
    for name in old_images.iter().chain(&superseded) {
        if let Some(r) = remove_image(name, &keep, &current) {
            removed.push(r);
        }
    }
    let left: String = superseded
        .iter()
        .filter(|r| !current.contains(*r) && image_tarball::inspect_id(r).is_some())
        .map(|r| format!("{r}\n"))
        .collect();
    let _ = if left.is_empty() { fs::remove_file(&sup_path) } else { fs::write(&sup_path, left) };
    // downloads no pin names any more
    let cache = image_tarball::cache_dir(home);
    let files: Vec<String> = fs::read_dir(&cache)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let mut freed = 0u64;
    for f in stale_cache_files(&files, &pins) {
        let p = cache.join(&f);
        freed += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        if fs::remove_file(&p).is_ok() {
            removed.push(format!("image-cache/{f}"));
        }
    }
    if !removed.is_empty() {
        println!("removed, no longer used:");
        for r in &removed {
            println!("  {r}");
        }
        if freed > 0 {
            println!("  ({} MiB of downloads)", freed >> 20);
        }
    }
    if !failed.is_empty() {
        return Err(format!("not updated: {} (errors above); run `shortshift update` again", failed.join(", ")));
    }
    Ok(())
}

/// Install `what` from its current pin, replacing the record.
fn reinstall(home: &ShortshiftHome, what: &What) -> Result<(), String> {
    match what {
        What::Toolchain(Toolchains::Opensstore) => {
            let engine = crate::opensstore_driver::Engine::installed(home)?;
            images::install_keyed(home, Toolchains::Opensstore, engine.image_key(), false).map(|_| ())
        }
        What::Toolchain(t) => images::install(home, *t, false).map(|_| ()),
        What::Addon(k) => images::install_addon(home, k, false).map(|_| ()),
        What::Chipdb(p) => match chipdb::pull_in(home, &p.stem, p.family)? {
            Some(_) => Ok(()),
            None => Err("nothing is published for it".into()),
        },
        What::OldChipdbFamily { .. } => Ok(()),
    }
}

#[cfg(test)]
#[path = "tests/update_tests.rs"]
mod tests;
