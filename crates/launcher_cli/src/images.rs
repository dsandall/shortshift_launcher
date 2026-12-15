//! Prebuilt toolchain images: the pins in `modules/images.toml` and what an install
//! recorded. Installing loads the pin's tarball for docker's architecture (fetched from
//! the image cache or the release, [`crate::image_tarball`]), else pulls `ref@digest`;
//! `--build-image` builds the pin's `context` locally instead. Either way the install marker records the resulting image ID, and
//! builds run that exact ID, so a later retag or pull of `ref` cannot change what an
//! installed toolchain runs.

use crate::image_tarball::{self, Tarball};
use crate::toolchain_stubs::Toolchains;
use crate::{ShortshiftHome, fs_state, run_checked};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const PINS: &str = "modules/images.toml";

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImagePin {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub digest: String,
    pub context: String,
    /// Dockerfile inside `context` when it is not `Dockerfile`.
    #[serde(default)]
    pub dockerfile: Option<String>,
    /// `--build-arg`s for a local build. A git-URL context pins them here (e.g. the
    /// fork's NEXTPNR_VERSION); a local directory context gets missing ones from git.
    #[serde(default)]
    pub build_args: BTreeMap<String, String>,
    /// Images a local build needs as `--build-arg`s, built first from directories under
    /// the home root: `{ ARG = "dir" }`. opensstore's image takes `SHORTSHIFT_CRATES`
    /// (this repo's crates, which the engine depends on), so its build never fetches this
    /// repo. A plain build arg works with docker's legacy builder (no BuildKit needed).
    #[serde(default)]
    pub arg_images: BTreeMap<String, String>,
    /// Prebuilt image as a `docker save` tarball, per architecture (`amd64`, `arm64`):
    /// `[<pin>.tarball.<arch>]`. Wins over `digest` when docker's architecture has one.
    #[serde(default)]
    pub tarball: BTreeMap<String, Tarball>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InstalledImage {
    #[serde(rename = "ref")]
    pub reference: String,
    /// Empty for a local `--build-image` install.
    pub digest: String,
    /// `docker image inspect` ID of what was installed; builds run this.
    pub image_id: String,
    pub how: InstallHow,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InstallHow {
    Pull,
    Build,
    /// Loaded from the pin's tarball (`digest` stays empty).
    Tarball,
}

pub fn parse_pins(text: &str) -> Result<BTreeMap<String, ImagePin>, String> {
    toml::from_str(text).map_err(|e| format!("invalid {PINS}: {e}"))
}

/// Per-user pin overrides: whole `[key]` entries here replace the shipped ones. The
/// launcher never writes this file, so overrides survive launcher upgrades.
pub const LOCAL_PINS: &str = "modules/images.local.toml";

/// A chipdb package's pin (`[chipdb-<device>]`); prebuilt when its digest is set.
pub fn chipdb_pin(home: &ShortshiftHome, device: &str) -> Result<Option<ImagePin>, String> {
    pin_key(home, &format!("chipdb-{device}"))
}

/// Every pin, shipped plus the local overrides (a local `[key]` replaces the shipped one).
pub fn pins(home: &ShortshiftHome) -> Result<BTreeMap<String, ImagePin>, String> {
    let mut all = BTreeMap::new();
    for rel in [PINS, LOCAL_PINS] {
        let path = home.root.join(rel);
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        all.extend(parse_pins(&text).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    Ok(all)
}

/// Whether a pin has something to download (a tarball or a registry digest), so installing
/// it needs no local build.
pub fn prepackaged(p: &ImagePin) -> bool {
    !p.tarball.is_empty() || !p.digest.is_empty()
}

/// Remove an add-on: its install record, and its image from docker (best effort: the image
/// may already be gone).
pub fn uninstall_addon(home: &ShortshiftHome, key: &str) -> Result<bool, String> {
    let Some(img) = addon_installed(home, key)? else { return Ok(false) };
    let _ = Command::new("docker").args(["image", "rm", &img.image_id]).output();
    let dir = addon_dir(home, key);
    fs::remove_dir_all(&dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))?;
    Ok(true)
}

fn pin_key(home: &ShortshiftHome, key: &str) -> Result<Option<ImagePin>, String> {
    for rel in [LOCAL_PINS, PINS] {
        let path = home.root.join(rel);
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if let Some(p) = parse_pins(&text)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .remove(key)
        {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

pub fn marker(home: &ShortshiftHome, name: Toolchains) -> PathBuf {
    home.state_dir(name).join("image.toml")
}

/// Add-ons that ship as an image (no toolchain of their own): `sta`, the Vivado STA
/// oracle's container half; `openxc7-legacy`, the nextpnr-xilinx f681eb3a openxc7 image that
/// `--flow legacy` runs while it is compared with the himbaechel default.
pub const ADDONS: &[&str] = &["sta", "openxc7-legacy"];

/// The image an openxc7 build in `family` runs: the toolchain's (himbaechel) or the
/// `openxc7-legacy` add-on's.
pub fn openxc7_image(home: &ShortshiftHome, family: crate::chipdb::Family) -> Result<String, String> {
    match family {
        crate::chipdb::Family::Himbaechel => require(home, Toolchains::Openxc7),
        crate::chipdb::Family::Legacy => addon_installed(home, "openxc7-legacy")?
            .map(|i| i.image_id)
            .ok_or_else(|| {
                "openxc7 --flow legacy needs its image; run `shortshift addon install openxc7-legacy`"
                    .to_string()
            }),
    }
}

pub fn addon_dir(home: &ShortshiftHome, key: &str) -> PathBuf {
    home.state_root().join("manager/addons").join(key)
}

pub fn installed(home: &ShortshiftHome, name: Toolchains) -> Result<Option<InstalledImage>, String> {
    read_marker(&marker(home, name))
}

pub fn addon_installed(home: &ShortshiftHome, key: &str) -> Result<Option<InstalledImage>, String> {
    read_marker(&addon_dir(home, key).join("image.toml"))
}

fn read_marker(path: &Path) -> Result<Option<InstalledImage>, String> {
    let path = path.to_path_buf();
    if !path.is_file() {
        return Ok(None);
    }
    let text =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| format!("invalid {}: {e}", path.display()))
}

/// The image a build of `name` runs: the installed ID, or an error naming the install step.
pub fn require(home: &ShortshiftHome, name: Toolchains) -> Result<String, String> {
    installed(home, name)?
        .map(|i| i.image_id)
        .ok_or_else(|| format!("{name} has no installed image; run `shortshift install {name}`"))
}

/// Provenance args a local checkout can state about itself: the opensstore commit and its
/// nextpnr fork's `git describe`, which the image records (bind records cite nextpnr's
/// version). Absent when the context is not a git checkout.
pub fn local_build_args(context: &Path) -> BTreeMap<String, String> {
    let git = |dir: &Path, args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let mut out = BTreeMap::new();
    let npnr = context.join("nextpnr-xilinx");
    if npnr.is_dir() {
        if let Some(v) = git(&npnr, &["describe", "--tags", "--always", "--dirty"]) {
            out.insert("NEXTPNR_VERSION".into(), v);
        }
        if let Some(r) = git(context, &["rev-parse", "HEAD"]) {
            out.insert("OPENSSTORE_REV".into(), r);
        }
    }
    out
}

/// What `install` will do for a pin, decided without touching docker.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Load this tarball (from the image cache or the release).
    Tarball(Tarball),
    Pull(String),
    Build {
        context: String,
        tag: String,
        dockerfile: Option<String>,
        build_args: BTreeMap<String, String>,
        arg_images: BTreeMap<String, String>,
    },
}

/// `arch` is docker's architecture; it picks the pin's tarball.
pub fn plan(p: &ImagePin, build: bool, root: &Path, arch: &str) -> Result<Plan, String> {
    if build && p.context.is_empty() {
        return Err(format!(
            "{} has no local build context; it is assembled on a host with its inputs \
             (see {PINS})",
            p.reference
        ));
    }
    if build {
        let context = if p.context.contains("://") {
            p.context.clone()
        } else {
            root.join(&p.context).display().to_string()
        };
        let mut build_args = p.build_args.clone();
        if !context.contains("://") {
            for (k, v) in local_build_args(Path::new(&context)) {
                build_args.entry(k).or_insert(v);
            }
        }
        let arg_images = p
            .arg_images
            .iter()
            .map(|(k, v)| (k.clone(), root.join(v).display().to_string()))
            .collect();
        return Ok(Plan::Build {
            context,
            tag: p.reference.clone(),
            dockerfile: p.dockerfile.clone(),
            build_args,
            arg_images,
        });
    }
    if let Some(t) = p.tarball.get(arch) {
        t.validate()?;
        return Ok(Plan::Tarball(t.clone()));
    }
    if p.digest.is_empty() {
        let have = if p.tarball.is_empty() {
            String::new()
        } else {
            format!(" for {arch} (tarballs: {})", p.tarball.keys().cloned().collect::<Vec<_>>().join(", "))
        };
        return Err(format!(
            "no published image for {}{have} yet (no tarball or digest in {PINS}); \
             build it locally with --build-image",
            p.reference
        ));
    }
    if !p.digest.starts_with("sha256:") {
        return Err(format!("{PINS}: digest for {} must be sha256:…", p.reference));
    }
    let base = p.reference.split_once('@').map_or(&*p.reference, |(b, _)| b);
    Ok(Plan::Pull(format!("{base}@{}", p.digest)))
}

pub fn install(home: &ShortshiftHome, name: Toolchains, build: bool) -> Result<InstalledImage, String> {
    install_keyed(home, name, &name.to_string(), build)
}

/// Install toolchain `name` from the pin `key` (opensstore's himbaechel engine installs from
/// `opensstore-himbaechel` into the same state directory).
pub fn install_keyed(
    home: &ShortshiftHome,
    name: Toolchains,
    key: &str,
    build: bool,
) -> Result<InstalledImage, String> {
    let rec = install_at(home, key, &home.state_dir(name), build)?;
    if name == Toolchains::Opensstore {
        cache_identity(home, &rec.image_id)?;
        extract_host_workspace(home, &rec.image_id)?;
    }
    Ok(rec)
}

/// Install an add-on image. `sta` also unpacks its RapidWright jar beside the marker:
/// the jar's sha is oracle key material, which host-side sstore hashes from a file.
pub fn install_addon(home: &ShortshiftHome, key: &str, build: bool) -> Result<InstalledImage, String> {
    if !ADDONS.contains(&key) {
        return Err(format!("unknown add-on {key:?} (known: {})", ADDONS.join(", ")));
    }
    let dir = addon_dir(home, key);
    let rec = install_at(home, key, &dir, build)?;
    if key == "sta" {
        docker_cp_out(&rec.image_id, "/opt/sta/rapidwright.jar", &dir.join("rapidwright.jar"))?;
    }
    Ok(rec)
}

fn docker_cp_out(image_id: &str, from: &str, to: &Path) -> Result<(), String> {
    let out = Command::new("docker")
        .args(["create", image_id])
        .output()
        .map_err(|e| format!("cannot run docker create: {e}"))?;
    if !out.status.success() {
        return Err(format!("docker create {image_id} failed"));
    }
    let cid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut c = Command::new("docker");
    c.arg("cp").arg(format!("{cid}:{from}")).arg(to);
    let r = run_checked(c, &format!("docker cp {from}"));
    let _ = Command::new("docker").args(["rm", "-f", &cid]).output();
    r
}

/// The shared base for a local toolchain build: present locally (pulled or built), else
/// built now from its pin's context.
fn ensure_local_base(home: &ShortshiftHome) -> Result<String, String> {
    let p = pin_key(home, "base")?.ok_or_else(|| format!("{PINS} has no [base] pin"))?;
    if image_id(&p.reference).is_ok() {
        return Ok(p.reference);
    }
    if !p.tarball.is_empty() {
        let arch = image_tarball::docker_arch();
        if p.tarball.contains_key(&arch) {
            ensure_tarball(home, "base", &p, &arch, 0)?;
            return Ok(p.reference);
        }
    }
    if !p.digest.is_empty() {
        let pulled = format!("{}@{}", p.reference, p.digest);
        let mut c = Command::new("docker");
        c.args(["pull", &pulled]);
        if run_checked(c, &format!("docker pull {pulled}")).is_ok() {
            let mut t = Command::new("docker");
            t.args(["tag", &pulled, &p.reference]);
            run_checked(t, "docker tag base")?;
            return Ok(p.reference);
        }
    }
    let ctx = home.root.join(&p.context);
    println!("building the shared base {} from {}", p.reference, ctx.display());
    let mut c = Command::new("docker");
    c.args(["build", "-t", &p.reference]).arg(&ctx);
    run_checked(c, "docker build base")?;
    Ok(p.reference)
}

/// Make pin `key`'s `arch` tarball image present in docker, tagged as its `ref`: already
/// loaded, else fetched (image cache, then the release) and loaded, after the pin it takes
/// its shared layers from. Returns the image ID.
pub fn ensure_tarball(
    home: &ShortshiftHome,
    key: &str,
    p: &ImagePin,
    arch: &str,
    depth: usize,
) -> Result<String, String> {
    let t = p
        .tarball
        .get(arch)
        .ok_or_else(|| format!("[{key}] has no {arch} tarball in {PINS}"))?;
    t.validate()?;
    if let Some(id) = image_tarball::inspect_id(&p.reference).filter(|id| t.accepts(id)) {
        return Ok(id);
    }
    if let Some(dep) = &t.layers_from {
        if depth > 4 || dep == key {
            return Err(format!("[{key}]'s tarball: layers_from = {dep:?} loops"));
        }
        let dp = pin_key(home, dep)?.ok_or_else(|| {
            format!("[{key}]'s tarball takes its layers from [{dep}], which {PINS} lacks")
        })?;
        ensure_tarball(home, dep, &dp, arch, depth + 1)?;
    }
    let path = image_tarball::fetch(&image_tarball::cache_dir(home), &image_tarball::base_url(), t)?;
    image_tarball::load(&path, &p.reference, t)
}

/// A prebuilt image for pin `key`, made present in docker: the tarball for docker's
/// architecture, else a pull of `ref@digest`. Returns the reference to use, or `None` when
/// nothing is published for the pin.
pub fn prebuilt(home: &ShortshiftHome, key: &str, p: &ImagePin) -> Result<Option<String>, String> {
    if !p.tarball.is_empty() {
        let arch = image_tarball::docker_arch();
        if p.tarball.contains_key(&arch) {
            ensure_tarball(home, key, p, &arch, 0)?;
            return Ok(Some(p.reference.clone()));
        }
    }
    if p.digest.is_empty() {
        return Ok(None);
    }
    let target = format!("{}@{}", p.reference, p.digest);
    let mut c = Command::new("docker");
    c.args(["pull", &target]); // streamed: docker prints per-layer progress
    run_checked(c, &format!("docker pull {target}"))?;
    Ok(Some(target))
}

fn install_at(
    home: &ShortshiftHome,
    key: &str,
    dir: &Path,
    build: bool,
) -> Result<InstalledImage, String> {
    let p = pin_key(home, key)?.ok_or_else(|| format!("{PINS} has no [{key}] image pin"))?;
    // docker is only asked for its architecture when the pin has tarballs to choose from
    let arch = if p.tarball.is_empty() || build { String::new() } else { image_tarball::docker_arch() };
    let (target, how) = match plan(&p, build, &home.root, &arch)? {
        Plan::Tarball(_) => {
            ensure_tarball(home, key, &p, &arch, 0)?;
            (p.reference.clone(), InstallHow::Tarball)
        }
        Plan::Pull(target) => {
            let mut c = Command::new("docker");
            c.args(["pull", &target]);
            run_checked(c, &format!("docker pull {target}"))?;
            (target, InstallHow::Pull)
        }
        Plan::Build { context, tag, dockerfile, build_args, arg_images } => {
            let base = if key == "base" { None } else { Some(ensure_local_base(home)?) };
            println!("compiling toolchain image {tag} from {context}");
            let mut c = Command::new("docker");
            c.args(["build", "-t", &tag]);
            for (arg, dir) in &arg_images {
                let img = format!("shortshift-{}:local", arg.to_lowercase().replace('_', "-"));
                let mut b = Command::new("docker");
                b.args(["build", "-q", "-t", &img]).arg(dir);
                run_checked(b, &format!("docker build {dir}"))?;
                c.arg("--build-arg").arg(format!("{arg}={img}"));
            }
            if let Some(f) = &dockerfile {
                // a git URL context reads -f inside the repository; a local one, under it
                if context.contains("://") {
                    c.arg("-f").arg(f);
                } else {
                    c.arg("-f").arg(Path::new(&context).join(f));
                }
            }
            for (k, v) in &build_args {
                c.arg("--build-arg").arg(format!("{k}={v}"));
            }
            if let Some(base) = &base {
                c.arg("--build-arg").arg(format!("BASE={base}"));
            }
            c.arg(&context);
            run_checked(c, &format!("docker build {context}"))?;
            (tag, InstallHow::Build)
        }
    };
    let image_id = image_id(&target)?;
    let rec = InstalledImage {
        reference: p.reference.clone(),
        digest: if how == InstallHow::Pull { p.digest.clone() } else { String::new() },
        image_id,
        how,
    };
    let path = dir.join("image.toml");
    let _lock = fs_state::directory_lock(dir)?;
    let text = toml::to_string(&rec).map_err(|e| format!("cannot encode image marker: {e}"))?;
    fs_state::atomic_write(&path, text.as_bytes())?;
    Ok(rec)
}

/// The image svelab elaborates in on the host: the installed opensstore image when there
/// is one, else the dev tag a source checkout builds.
pub fn svelab_image(home: &ShortshiftHome) -> String {
    match installed(home, Toolchains::Opensstore) {
        Ok(Some(i)) => i.image_id,
        _ => svelab::SVELAB_IMAGE.to_string(),
    }
}

/// `/opt/opensstore/identity.json` from the installed opensstore image (content shas of
/// the nextpnr, sstore and chipdb it runs), cached beside the marker at install.
pub fn opensstore_identity(home: &ShortshiftHome) -> Result<serde_json::Value, String> {
    let path = home.state_dir(Toolchains::Opensstore).join("identity.json");
    let text =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))
}

fn cache_identity(home: &ShortshiftHome, image_id: &str) -> Result<(), String> {
    let out = Command::new("docker")
        .args(["run", "--rm", "--entrypoint", "cat", image_id, "/opt/opensstore/identity.json"])
        .output()
        .map_err(|e| format!("cannot run docker: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "image {image_id} has no /opt/opensstore/identity.json — not an opensstore image"
        ));
    }
    serde_json::from_slice::<serde_json::Value>(&out.stdout)
        .map_err(|e| format!("invalid identity.json in {image_id}: {e}"))?;
    let path = home.state_dir(Toolchains::Opensstore).join("identity.json");
    fs_state::atomic_write(&path, &out.stdout)
}

/// The host workspace an image install unpacks for host-side `sstore` (vault collect,
/// the STA oracle): `modules/opensstore` (make layer + helpers) and `bin/sstore` from
/// the image, plus `bin/sstore-host`, which points sstore at this workspace for projects
/// that live outside any checkout.
pub fn host_workspace(home: &ShortshiftHome) -> PathBuf {
    home.state_dir(Toolchains::Opensstore).join("workspace")
}

fn extract_host_workspace(home: &ShortshiftHome, image_id: &str) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Ok(()); // the image's sstore is a Linux binary; host steps need Linux
    }
    let ws = host_workspace(home);
    if ws.exists() {
        fs::remove_dir_all(&ws).map_err(|e| format!("cannot clear {}: {e}", ws.display()))?;
    }
    fs::create_dir_all(ws.join("modules"))
        .and_then(|_| fs::create_dir_all(ws.join("bin")))
        .map_err(|e| format!("cannot create {}: {e}", ws.display()))?;
    docker_cp_out(image_id, "/repo/modules/opensstore", &ws.join("modules/opensstore"))?;
    docker_cp_out(image_id, "/usr/local/bin/sstore", &ws.join("bin/sstore"))?;
    let wrapper = ws.join("bin/sstore-host");
    let script = format!(
        "#!/bin/sh\nSSTORE_WORKSPACE={ws} exec {bin} \"$@\"\n",
        ws = shell_quote(&ws.display().to_string()),
        bin = shell_quote(&ws.join("bin/sstore").display().to_string()),
    );
    fs::write(&wrapper, script).map_err(|e| format!("cannot write {}: {e}", wrapper.display()))?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("cannot chmod {}: {e}", wrapper.display()))?;
    Ok(())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn image_id(target: &str) -> Result<String, String> {
    let out = Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", target])
        .output()
        .map_err(|e| format!("cannot run docker image inspect: {e}"))?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || id.is_empty() {
        return Err(format!("docker has no image {target} after install"));
    }
    Ok(id)
}

#[cfg(test)]
#[path = "tests/images_tests.rs"]
mod tests;
