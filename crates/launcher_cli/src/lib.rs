//! shortshift toolchain manager — the rustup-like layer.
//!
//! A toolchain is a directory + a `toolchain.toml` manifest. The manager installs
//! toolchains (per-channel logic in [`toolchain_stubs`]), records a default, resolves
//! one, and drives a design build itself: supported source toolchains use an arbitrated
//! make plan, except opensstore, which self-drives through [`opensstore_driver`] and
//! states its execution contract in a runtime.toml rather than the environment.
//! (`[entry] build`, where a toolchain would own its own driving, is parsed and REFUSED
//! until wired up — see `toolchain_stubs::Toolchain::load`.)
//!
//! **The home holds the repo's layout.** The launcher unpacks its embedded support files
//! into `~/.shortshift` (`ensure_home`), so `toolchains_dir()` is the home's `modules/` and
//! every toolchain lives at `modules/<name>`. Nothing is symlinked in from a user path:
//! a toolchain that needs something outside the home handles that in its own build
//! script, not at this layer. A dev pointing `SHORTSHIFT_HOME` at
//! their own checkout of this repo runs from that checkout instead.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

pub mod arbitrate;
pub mod bitfix;
pub mod chipdb;
pub mod cli_options;
pub mod design_decl;
/// The embedded support files (build.rs).
pub mod share {
    include!(concat!(env!("OUT_DIR"), "/share.rs"));
}
pub mod editors;
pub mod doctor;
pub mod style;
pub mod flash;
pub mod run;
pub mod setup;
pub mod vivado_discovery;
pub mod vivado_setup;
pub mod sim;
pub mod tool_output;
pub mod image_tarball;
pub mod images;
mod fs_state;
pub mod opensstore_driver;
pub mod oracle_data;
pub mod part;
pub mod release;
pub mod uninstall;
pub mod views;
pub mod update;
pub mod usbip_relay;
pub mod sources;
pub mod store_cache;
pub mod toolchain_stubs;
pub mod vault;
use toolchain_stubs::{Toolchain, Toolchains};

#[cfg(test)]
#[path = "tests/lib_tests.rs"]
mod tests;

/// The JSON Schema editors check `shortshift.toml` against (with the even-better-toml
/// extension): unknown keys and wrong types show as errors while typing.
pub const SHORTSHIFT_SCHEMA: &str = include_str!("../shortshift.schema.json");

pub const REPO_URL: &str = "https://github.com/dsandall/shortshift_launcher.git";
pub const REPO_DEFAULT_BRANCH: &str = "trunk";

/// Where the launcher keeps its state (manager/, chipdb/, image-cache/, oracle/) for a home
/// at `root`: directly in it for the installed home (`~/.shortshift`), and in a hidden
/// `.shortshift/` for a git checkout used as a home, to keep state out of the source tree.
pub fn state_root_of(root: &std::path::Path) -> PathBuf {
    if root.join(".git").exists() { root.join(".shortshift") } else { root.to_path_buf() }
}

/// The launcher's stamp, relative to the state root: written after unpacking.
pub const SHARE_STAMP_FILE: &str = "manager/share.stamp";

/// Top-level entries of an installed home that hold the launcher's state.
pub const STATE_ENTRIES: [&str; 6] = ["manager", "chipdb", "image-cache", "oracle", "tools", "default"];

/// Every top-level name the launcher writes in an installed home: its state and the first
/// component of each embedded file (`crates`, `examples`, `images`, `modules`, `scripts`).
pub fn owned_top_level() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = STATE_ENTRIES.to_vec();
    for (rel, _, _) in share::SHARE {
        let top = rel.split('/').next().unwrap_or(rel);
        if !v.contains(&top) {
            v.push(top);
        }
    }
    v
}

/// Whether the vivado toolchain counts as installed: in a developer checkout always (as
/// before), else after `install vivado` or when Vivado can be found.
pub fn vivado_usable(checkout: bool, marker: bool, findable: bool) -> bool {
    checkout || marker || findable
}

/// `VIVADO_BIN` is set, or a `vivado` is on PATH (looked up, not run: it starts slowly).
fn vivado_findable() -> bool {
    env::var_os("VIVADO_BIN").is_some_and(|v| !v.is_empty())
        || env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|d| d.join("vivado").is_file()))
}

/// What [`ShortshiftHome::copy_examples`] did: files written, and files already there.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExamplesCopied {
    pub copied: usize,
    pub already: usize,
    /// Examples made into git repositories this time ([`git_init_example`]).
    pub repos: usize,
}

/// What an example's `.gitignore` leaves out: build output and local build history (the
/// same two lines NEW_PROJECT.md has students write).
pub const EXAMPLE_GITIGNORE: &str = "build/\n.vault/\n";

/// Make a freshly copied example its own git repository with one commit, so `git diff`
/// shows the student's changes and `git restore .` undoes them. The commit's author is
/// fixed ("shortshift examples"): it works before the student sets a git identity, and the
/// student's own commits carry theirs. Skipped (false) when the folder is already a
/// repository or git is missing or fails; the files stay either way.
pub fn git_init_example(dir: &std::path::Path) -> bool {
    if dir.join(".git").exists() {
        return false;
    }
    if !dir.join(".gitignore").exists() && fs::write(dir.join(".gitignore"), EXAMPLE_GITIGNORE).is_err() {
        return false;
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "init.defaultBranch=main", "-c", "user.name=shortshift examples", "-c", "user.email=examples@shortshift.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let ok = git(&["init", "-q"]) && git(&["add", "-A"]) && git(&["commit", "-q", "-m", "The example as shortshift ships it"]);
    if !ok {
        let _ = fs::remove_dir_all(dir.join(".git"));
    }
    ok
}

impl ExamplesCopied {
    /// One line for the user.
    pub fn summary(&self, dest: &std::path::Path) -> String {
        let line = match (self.copied, self.already) {
            (0, _) => format!("the examples are already in {}", dest.display()),
            (n, 0) => format!("copied {n} files into {}", dest.display()),
            (n, k) => format!("copied {n} files into {} ({k} were already there)", dest.display()),
        };
        if self.repos == 0 { line } else { line + "; each example is a git repository (`git diff` shows your changes)" }
    }
}

/// The manager's home — `~/.shortshift` (override with `SHORTSHIFT_HOME`): the launcher's
/// unpacked support files plus its state (see [`state_root_of`]). See the module docs.
pub struct ShortshiftHome {
    pub root: PathBuf,
}

impl ShortshiftHome {
    pub fn from_env() -> Result<ShortshiftHome, String> {
        let root = match env::var_os("SHORTSHIFT_HOME") {
            Some(v) => PathBuf::from(v),
            None => {
                let home = env::var_os("HOME").ok_or("HOME is not set")?;
                PathBuf::from(home).join(".shortshift")
            }
        };
        Ok(ShortshiftHome { root })
    }

    /// See [`state_root_of`].
    pub fn state_root(&self) -> PathBuf {
        state_root_of(&self.root)
    }

    /// Homes made before 2026-12-08 kept state in `~/.shortshift/.shortshift/`. Move each
    /// entry up into the home (unless one of that name is already there) and drop the
    /// empty folder; a leftover means a conflict, reported and left alone. Only an old
    /// home is migrated ([`Self::is_old_nested_home`]): `SHORTSHIFT_HOME=$HOME` with the
    /// real home at `~/.shortshift` looks the same one level down, and must not be.
    fn migrate_nested_state(&self) -> Result<(), String> {
        let old = self.root.join(".shortshift");
        if !self.is_old_nested_home() {
            return Ok(());
        }
        let Ok(rd) = fs::read_dir(&old) else { return Ok(()) };
        for e in rd.flatten() {
            let dst = self.root.join(e.file_name());
            if !dst.exists() {
                fs::rename(e.path(), &dst)
                    .map_err(|err| format!("cannot move {} to {}: {err}", e.path().display(), dst.display()))?;
            }
        }
        if fs::remove_dir(&old).is_err() {
            eprintln!("shortshift: {} still has entries that also exist in {}; left in place", old.display(), self.root.display());
        }
        Ok(())
    }

    /// A home in the pre-2026-12-08 layout: the stamp in `.shortshift/`, and nothing at
    /// the top but the launcher's own entries. A folder that also holds other files (a
    /// user's home folder whose `.shortshift` is the real home) is not one.
    fn is_old_nested_home(&self) -> bool {
        self.root.join(".shortshift").join(SHARE_STAMP_FILE).is_file()
            && self.foreign_entries().iter().all(|e| e == ".shortshift")
    }

    /// Whether the launcher has unpacked into this home before (its stamp is there, at the
    /// top or in an old home's nested state folder).
    pub fn is_stamped(&self) -> bool {
        self.root.join(SHARE_STAMP_FILE).is_file() || self.is_old_nested_home()
    }

    /// Entries of the home folder the launcher does not own (sorted). Empty for a new or
    /// missing folder.
    pub fn foreign_entries(&self) -> Vec<String> {
        let owned: Vec<&str> = owned_top_level();
        let mut v: Vec<String> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !owned.contains(&n.as_str()))
            .collect();
        v.sort();
        v
    }

    /// A home that is a git checkout supplies its own support files (developers, and the
    /// opt-in checkout mode); any other home gets the launcher's embedded copy.
    pub fn is_checkout(&self) -> bool {
        self.root.join(".git").exists()
    }

    /// Unpack the embedded support files into a non-checkout home when this launcher's
    /// copy differs from what is there (a stamp over every path and byte). Only the
    /// launcher's own paths are written; nothing else in the home is touched.
    pub fn ensure_home(&self) -> Result<(), String> {
        if self.is_checkout() {
            return Ok(());
        }
        // a folder that is not (yet) a shortshift home and holds other files: unpacking would
        // mix the launcher's files into it, and `uninstall` could not tell them apart
        if !self.is_stamped() {
            let foreign = self.foreign_entries();
            if !foreign.is_empty() {
                let shown: Vec<&str> = foreign.iter().take(5).map(String::as_str).collect();
                return Err(format!(
                    "{} is not a shortshift home and already holds other files ({}{}). \
                     Set SHORTSHIFT_HOME to a new or empty folder, or unset it to use ~/.shortshift",
                    self.root.display(),
                    shown.join(", "),
                    if foreign.len() > shown.len() { ", ..." } else { "" }
                ));
            }
        }
        self.migrate_nested_state()?;
        let stamp_path = self.state_root().join(SHARE_STAMP_FILE);
        if fs::read_to_string(&stamp_path).is_ok_and(|s| s.trim() == share::SHARE_STAMP) {
            return Ok(());
        }
        let state = self.state_root().join("manager");
        let _lock = fs_state::directory_lock(&state)?;
        // another launcher's pins: remember the refs this one drops, for `shortshift update`
        if let (Ok(old), Some((_, new, _))) = (
            fs::read_to_string(self.root.join(images::PINS)),
            share::SHARE.iter().find(|(rel, _, _)| *rel == images::PINS),
        ) {
            update::note_superseded(self, &old, &String::from_utf8_lossy(new));
        }
        for (rel, bytes, exec) in share::SHARE {
            let dst = self.root.join(rel);
            if let Some(d) = dst.parent() {
                fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            }
            fs_state::atomic_write(&dst, bytes)?;
            if *exec {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&dst, fs::Permissions::from_mode(0o755))
                    .map_err(|e| format!("cannot chmod {}: {e}", dst.display()))?;
            }
        }
        fs_state::atomic_write(&stamp_path, share::SHARE_STAMP.as_bytes())
    }

    /// Copy the embedded examples into `dest`. Files already there with the same content
    /// are skipped (running it twice, or after setup copied them, is fine); a file that
    /// differs is never overwritten, and then nothing is copied.
    pub fn copy_examples(dest: &std::path::Path) -> Result<ExamplesCopied, String> {
        let files: Vec<_> = share::SHARE
            .iter()
            .filter_map(|(rel, bytes, exec)| rel.strip_prefix("examples/").map(|sub| (dest.join(sub), crate::editors::pin_schema(rel, bytes), *exec)))
            .collect();
        let mut done = ExamplesCopied::default();
        for (dst, bytes, _) in &files {
            if dst.exists() {
                if fs::read(dst).is_ok_and(|have| have == *bytes) {
                    done.already += 1;
                } else {
                    return Err(format!(
                        "{} exists and differs from shortshift's copy; nothing copied. \
                         Pick another folder, or move that file aside",
                        dst.display()
                    ));
                }
            }
        }
        for (dst, bytes, exec) in &files {
            if dst.exists() {
                continue;
            }
            if let Some(d) = dst.parent() {
                fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            }
            fs::write(dst, bytes).map_err(|e| format!("cannot write {}: {e}", dst.display()))?;
            if *exec {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dst, fs::Permissions::from_mode(0o755));
            }
            done.copied += 1;
        }
        // each example folder that was new here becomes its own repository
        let mut tops: Vec<PathBuf> = files.iter().filter_map(|(d, _, _)| d.strip_prefix(dest).ok()?.components().next().map(|c| dest.join(c))).collect();
        tops.dedup();
        for top in tops {
            if top.is_dir() && !top.join(".git").exists() && git_init_example(&top) {
                done.repos += 1;
            }
        }
        Ok(done)
    }

    pub fn toolchains_dir(&self) -> PathBuf {
        self.root.join("modules")
    }

    pub fn default_file(&self) -> PathBuf {
        self.root.join("default")
    }

    /// The manager's own state for `name`, kept OUT of the toolchain's tree — that tree is
    /// tracked in the checkout (or is a submodule), and writing there would dirty it.
    /// In a checkout home that is `<root>/.shortshift/`, the repo's gitignored state dir;
    /// see [`state_root_of`].
    pub fn state_dir(&self, name: Toolchains) -> PathBuf {
        self.state_root().join("manager").join(name.to_string())
    }

    /// The marker stamped once a source toolchain's `[source] build` has SUCCEEDED.
    pub fn install_marker(&self, name: Toolchains) -> PathBuf {
        self.state_dir(name).join("source.toml")
    }

    /// Is `name` usable? Its manifest must be present — and for a source toolchain, so
    /// must the install marker. A src toolchain's manifest is *tracked*, so it appears the
    /// moment its submodule inits, long before its build has run (or after that build has
    /// failed); only the marker proves it was built.
    ///
    /// An image toolchain also needs its image marker: openxc7 always (its make layer is
    /// the submodule, its tools the image); opensstore runs entirely from its image, so the
    /// marker alone installs it, while a dev checkout's source build still counts.
    ///
    /// vivado's manifest is unpacked into every home, but Vivado itself is the user's: it
    /// counts once `install vivado` ran (its marker), or Vivado is findable.
    fn is_installed(&self, name: Toolchains) -> bool {
        let image = images::marker(self, name).is_file();
        if name == Toolchains::Opensstore && image {
            return true;
        }
        match Toolchain::load(&self.toolchains_dir().join(name.to_string())) {
            Ok(tc) => {
                (tc.source.is_none() || self.install_marker(name).is_file())
                    && (name != Toolchains::Openxc7 || image)
                    && (name != Toolchains::Vivado
                        || vivado_usable(self.is_checkout(), self.vivado_marker().is_file(), vivado_findable()))
            }
            Err(_) => false,
        }
    }

    /// Written by `install vivado`.
    pub fn vivado_marker(&self) -> PathBuf {
        self.state_dir(Toolchains::Vivado).join("installed")
    }

    /// Installed toolchain names — the checkout's `modules/*` that are usable.
    ///
    /// A toolchain whose manifest we REFUSE is not usable, so it does not list — but it warns
    /// on the way past. Dropping it silently is how a rejected manifest looks identical to a
    /// toolchain that was never there.
    pub fn installed(&self) -> Vec<Toolchains> {
        let mut names = Vec::new();
        if let Ok(entries) = fs::read_dir(self.toolchains_dir()) {
            for entry in entries.flatten() {
                // The dir name IS the toolchain identity, and this is where that string is
                // first seen — so parse it to the enum HERE, at the fs boundary. A dir not
                // named for a known toolchain is not one of ours; skip without noise.
                let Some(name) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<Toolchains>().ok())
                else {
                    continue;
                };
                if self.is_installed(name) {
                    names.push(name);
                } else if entry.path().join("toolchain.toml").is_file()
                    && let Err(why) = Toolchain::load(&entry.path())
                {
                    eprintln!("shortshift: skipping {name} — {why}");
                }
            }
        }
        if !names.contains(&Toolchains::Opensstore) && self.is_installed(Toolchains::Opensstore) {
            names.push(Toolchains::Opensstore);
        }
        names.sort_by_key(|t| t.to_string());
        names
    }

    /// The recorded default, parsed at THIS boundary (the file is the input). Empty/absent is
    /// `Ok(None)`; a non-empty value that isn't a known toolchain is corruption of
    /// user-writable state — surfaced, not silently dropped.
    pub fn get_default(&self) -> Result<Option<Toolchains>, String> {
        let raw = match fs::read_to_string(self.default_file()) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(None);
        }
        raw.parse::<Toolchains>()
            .map(Some)
            .map_err(|e| format!("{}: {e}", self.default_file().display()))
    }

    pub fn set_default(&self, name: Toolchains) -> Result<(), String> {
        if !self.is_installed(name) {
            return Err(self.not_installed(name));
        }
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        fs::write(self.default_file(), format!("{name}\n")).map_err(|e| e.to_string())
    }

    /// Which toolchain to use: the explicit one, else the recorded default.
    pub fn resolve(&self, requested: Option<Toolchains>) -> Result<(Toolchains, PathBuf), String> {
        // No --toolchain and no `shortshift default`: the stock openxc7 monolithic flow.
        let name = match requested {
            Some(t) => t,
            None => self.get_default()?.unwrap_or(Toolchains::Openxc7),
        };
        if !self.is_installed(name) {
            return Err(self.not_installed(name));
        }
        Ok((name, self.toolchains_dir().join(name.to_string())))
    }

    /// Why `name` isn't usable. A toolchain the checkout ALREADY carries — an uninited
    /// submodule (the common case straight after a bootstrap: the dir is there but empty)
    /// or one whose `[source] build` hasn't run — is not a missing toolchain, and saying
    /// "no such toolchain" would send the reader looking for the wrong problem.
    fn not_installed(&self, name: Toolchains) -> String {
        let dir = self.toolchains_dir().join(name.to_string());
        if dir.exists() {
            // A manifest we REFUSE (an un-wired [entry]/flavor, or malformed toml) reads as
            // not-installed, because `is_installed` can only answer yes/no. Say WHY here, or
            // the toolchain would quietly vanish and the reader would hunt the wrong problem.
            if let Err(why) = Toolchain::load(&dir) {
                return why;
            }
            return format!(
                "toolchain {name} is in the checkout at {} but not installed — run \
                 `shortshift install {name}`",
                dir.display()
            );
        }
        format!("no installed toolchain named {name}; run `shortshift install {name}`")
    }

    /// Make the home root a shortshift checkout, so `modules/<name>` resolves. Called
    /// by every install (it is the manager's bootstrap — you can't install a toolchain
    /// before the tree that holds it exists).
    ///
    /// An existing `.git` is left ALONE: that's either a previous bootstrap or the dev's
    /// own checkout via `SHORTSHIFT_HOME`, and re-pointing someone's working tree at
    /// `origin/trunk` would be a destructive surprise. A fresh root is cloned in place
    /// (init + fetch + checkout rather than `git clone`, which refuses a non-empty dir —
    /// the root already holds `default` once a toolchain has been selected).
    pub fn ensure_repo(&self, branch: Option<&str>) -> Result<(), String> {
        // SHORTSHIFT_REPO overrides the clone source — for a fork, and for testing the
        // bootstrap against a local repo without reaching GitHub.
        let url = env::var("SHORTSHIFT_REPO").unwrap_or_else(|_| REPO_URL.to_string());
        self.ensure_repo_from(&url, branch)
    }

    fn ensure_repo_from(&self, url: &str, branch: Option<&str>) -> Result<(), String> {
        // this home becomes a checkout, whose state lives in its hidden .shortshift/; fixed
        // here, since `.git` appears partway through (state_root would flip mid-bootstrap)
        let state = self.root.join(".shortshift/manager");
        let _lock = fs_state::directory_lock(&state)?;
        let pending = state.join("bootstrap.json");
        if self.root.join(".git").exists() && !pending.exists() {
            return Ok(());
        }
        let branch = branch.unwrap_or(REPO_DEFAULT_BRANCH);
        let request = serde_json::json!({ "url": url, "branch": branch });
        if pending.exists() {
            let previous: serde_json::Value = serde_json::from_slice(
                &fs::read(&pending)
                    .map_err(|e| format!("cannot read {}: {e}", pending.display()))?,
            )
            .map_err(|e| format!("invalid {}: {e}", pending.display()))?;
            if previous != request {
                return Err(format!(
                    "unfinished bootstrap in {} requested {previous}; retry with the same repository and branch",
                    self.root.display()
                ));
            }
        } else {
            fs_state::atomic_write(
                &pending,
                &serde_json::to_vec(&request).expect("request serializes"),
            )?;
        }
        println!("bootstrapping {} <- {url} ({branch})", self.root.display());
        self.git(&["init", "-q"], "git init")?;
        // Repeating these steps repairs an interrupted bootstrap owned by this manager.
        let has_origin = Command::new("git")
            .args(["remote", "get-url", "origin"])
            .current_dir(&self.root)
            .output()
            .map_err(|e| format!("cannot inspect bootstrap origin: {e}"))?
            .status
            .success();
        if has_origin {
            self.git(&["remote", "set-url", "origin", url], "git remote set-url")?;
        } else {
            self.git(&["remote", "add", "origin", url], "git remote add")?;
        }
        self.git(&["fetch", "--quiet", "origin"], "git fetch")?;
        // Refuse collisions with pre-existing files in a non-empty home.
        self.git(
            &["checkout", "-B", branch, &format!("origin/{branch}")],
            "git checkout",
        )
        .map_err(|e| format!("{e} — is {branch:?} a ref on {url}?"))?;
        fs::remove_file(&pending)
            .map_err(|e| format!("cannot complete bootstrap {}: {e}", pending.display()))
    }

    /// Init `modules/<name>` when it's a submodule. A no-op for a toolchain tracked
    /// directly in the repo (vivado), so callers don't need to know which is which.
    pub fn init_toolchain_submodule(&self, name: Toolchains) -> Result<(), String> {
        let path = format!("modules/{name}");
        if !self.root.join(".gitmodules").is_file() {
            return Ok(());
        }
        let listed = Command::new("git")
            .args(["config", "-f", ".gitmodules", "--get-regexp", "path"])
            .current_dir(&self.root)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!(" {path}\n")))
            .unwrap_or(false);
        if !listed {
            return Ok(());
        }
        self.git(
            &["submodule", "update", "--init", &path],
            "git submodule update",
        )
    }

    fn git(&self, args: &[&str], what: &str) -> Result<(), String> {
        let mut command = Command::new("git");
        command.args(args).current_dir(&self.root);
        run_checked(command, what)
    }

    /// Guard an install. Deliberately NOT "the dir exists": a source toolchain's dir is
    /// tracked in the checkout, so it always exists — re-running the install on an unbuilt
    /// (or half-built) one is exactly the retry we want to allow.
    pub fn reject_if_installed(&self, name: Toolchains) -> Result<(), String> {
        if self.is_installed(name) {
            return Err(format!(
                "toolchain {name} is already installed at {}",
                self.toolchains_dir().join(name.to_string()).display()
            ));
        }
        Ok(())
    }
}

/// Run a child process, mapping a non-zero exit or spawn failure to an error. Shared by
/// the toolchain stubs (git/curl/tar + the in-repo build script).
/// `uid:gid` of this process, for containers that write into the user's tree.
pub fn host_uid_gid() -> Option<String> {
    let id = |flag: &str| {
        Command::new("id")
            .arg(flag)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    Some(format!("{}:{}", id("-u")?, id("-g")?))
}

fn run_checked(mut command: Command, what: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|e| format!("cannot run {what}: {e}"))?;
    if !status.success() {
        return Err(format!("{what} failed ({status})"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/testutil.rs"]
pub(crate) mod testutil;
