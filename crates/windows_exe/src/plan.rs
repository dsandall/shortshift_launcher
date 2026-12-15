//! Setup's schedule, the pure half: its tasks in order, which of them gate "ready", what
//! each waits for, what it downloads, and the choices a resumed setup reads back. main.rs
//! runs the tasks; the window shows one row per task.
//!
//! The order: the shortshift command (the copy in Programs the post-restart resume runs),
//! then WSL, the only step that may need a restart, so the restart comes first. The core
//! tasks follow in one line (Linux system, user, launcher, Docker, toolchain); once they are
//! done, `shortshift build` works and the window says so. The extras (usbipd-win, the
//! editor, Surfer) run beside the core and may finish after it. Every download starts at
//! the beginning, except the Linux system's own files on a PC that still needs WSL: those
//! wait for WSL's install, whose download they would otherwise slow down.

/// One row of the installer window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Command,
    Wsl,
    Distro,
    User,
    Launcher,
    Docker,
    Toolchain,
    Usbipd,
    Editor,
    Surfer,
}

impl Task {
    pub const ALL: [Task; 10] = [
        Task::Command,
        Task::Wsl,
        Task::Distro,
        Task::User,
        Task::Launcher,
        Task::Docker,
        Task::Toolchain,
        Task::Usbipd,
        Task::Editor,
        Task::Surfer,
    ];

    /// The core: done, `shortshift build` works. The rest are extras.
    pub fn gates_ready(self) -> bool {
        !matches!(self, Task::Usbipd | Task::Editor | Task::Surfer)
    }

    /// Its row in the window.
    pub fn title(self) -> &'static str {
        match self {
            Task::Command => "Make the shortshift command available in Windows",
            Task::Wsl => "WSL (Windows Subsystem for Linux)",
            Task::Distro => "shortshift Linux system",
            Task::User => "Linux user",
            Task::Launcher => "shortshift in the Linux system",
            Task::Docker => "Docker in the Linux system",
            Task::Toolchain => "Toolchains",
            Task::Usbipd => "USB flashing (usbipd-win)",
            Task::Editor => "Code editors",
            Task::Surfer => "Surfer waveform viewer",
        }
    }

    /// The task that must finish before this one starts, beyond the core's own line.
    /// usbipd-win's MSI waits for WSL: Windows runs one MSI install at a time, and WSL's
    /// install is one.
    pub fn waits_for(self, _c: &Choices) -> Option<Task> {
        match self {
            Task::Usbipd => Some(Task::Wsl),
            _ => None,
        }
    }
}

#[cfg(test)]
pub use crate::editors::{SURFER_EXTENSION, VAPORVIEW_EXTENSION};
pub use crate::editors::{Editor, editor_settings, settings_with, tasks_with, wsl_terminal_settings};

/// The WSL distribution setup creates (VSCodium's terminal opens in it).
pub const DISTRO: &str = "shortshift";

/// The options card's choices: each toolchain and each editor is its own checkbox (any mix,
/// including none). Setup writes them down before a restart, so the resumed setup does what
/// the student chose and not the window's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choices {
    pub usbipd: bool,
    pub opensstore: bool,
    pub openxc7: bool,
    pub codium: bool,
    pub vscode: bool,
    pub surfer: bool,
}

impl Default for Choices {
    /// The options card's defaults: VSCodium, openxc7, usbipd-win.
    fn default() -> Self {
        Choices { usbipd: true, opensstore: false, openxc7: true, codium: true, vscode: false, surfer: false }
    }
}

impl Choices {
    /// The chosen editors, VSCodium first.
    pub fn editors(&self) -> Vec<Editor> {
        [(self.codium, Editor::Codium), (self.vscode, Editor::VsCode)].into_iter().filter(|c| c.0).map(|c| c.1).collect()
    }

    /// The chosen Docker toolchains, in default order: the first one is the default.
    pub fn toolchains(&self) -> Vec<&'static str> {
        [(self.openxc7, "openxc7"), (self.opensstore, "opensstore")].into_iter().filter(|c| c.0).map(|c| c.1).collect()
    }

    pub fn format(&self) -> String {
        let b = |v: bool| if v { "yes" } else { "no" };
        format!(
            "usbipd={}\nopenxc7={}\nopensstore={}\ncodium={}\nvscode={}\nsurfer={}\n",
            b(self.usbipd), b(self.openxc7), b(self.opensstore), b(self.codium), b(self.vscode), b(self.surfer)
        )
    }

    /// Missing or unreadable keys keep the default. Older files: `editor=codium|vscode|no`
    /// (one editor), or 0.1.x's `vscode=yes` alone (VS Code instead of VSCodium).
    pub fn parse(text: &str) -> Choices {
        let mut c = Choices::default();
        let mut saw_codium = false;
        let mut saw_vscode = false;
        for l in text.lines() {
            let Some((k, v)) = l.trim().split_once('=') else { continue };
            if k.trim() == "editor" {
                match v.trim() {
                    "vscode" => (c.codium, c.vscode) = (false, true),
                    "codium" => (c.codium, c.vscode) = (true, false),
                    "no" => (c.codium, c.vscode) = (false, false),
                    _ => continue,
                }
                (saw_codium, saw_vscode) = (true, true);
                continue;
            }
            let v = match v.trim() {
                "yes" => true,
                "no" => false,
                _ => continue,
            };
            match k.trim() {
                "usbipd" => c.usbipd = v,
                // `toolchain` was opensstore's key in 0.1.x. Those files predate the
                // openxc7 default, so its absence means unticked when an old setup resumes.
                "toolchain" => {
                    c.opensstore = v;
                    c.openxc7 = false;
                }
                "opensstore" => c.opensstore = v,
                "openxc7" => c.openxc7 = v,
                "codium" => (c.codium, saw_codium) = (v, true),
                "vscode" => (c.vscode, saw_vscode) = (v, true),
                "surfer" => c.surfer = v,
                _ => {}
            }
        }
        if saw_vscode && !saw_codium && c.vscode {
            c.codium = false;
        }
        c
    }

    /// The rows the window shows: the core always, an extra when chosen.
    pub fn tasks(&self) -> Vec<Task> {
        Task::ALL
            .into_iter()
            .filter(|t| match t {
                Task::Usbipd => self.usbipd,
                Task::Editor => self.codium || self.vscode,
                Task::Surfer => self.surfer,
                _ => true,
            })
            .collect()
    }
}

/// The Vivado row of the options card: Vivado is never installed, only found. `found` is the
/// newest installation's version on this PC. Builds in the Linux system cannot use a
/// Windows Vivado yet, so a found one is reported as such rather than as ready.
pub fn vivado_row(found: Option<&str>) -> (bool, String) {
    match found {
        Some(version) => (true, format!("detected {version} · builds support coming (not installed by shortshift)")),
        None => (false, "not found ·".to_string()), // the window adds the AMD link
    }
}

/// A row's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Running,
    Done,
    /// finished without doing its job (an optional install that did not happen)
    Skipped,
    Failed,
}

impl State {
    pub fn finished(self) -> bool {
        matches!(self, State::Done | State::Skipped | State::Failed)
    }
}

/// Ready: every core row finished without failing. `shortshift build` works from here.
pub fn ready(rows: &[(Task, State)]) -> bool {
    rows.iter()
        .filter(|(t, _)| t.gates_ready())
        .all(|(_, s)| matches!(s, State::Done | State::Skipped))
}

/// Extras still pending or running: what closing the window or restarting would cut short.
pub fn still_running(rows: &[(Task, State)]) -> Vec<Task> {
    rows.iter().filter(|(t, s)| !t.gates_ready() && !s.finished()).map(|(t, _)| *t).collect()
}

/// What is already on the PC, as far as the downloads care.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Have {
    pub usbipd: bool,
    /// installed already: VSCodium, VS Code
    pub codium: bool,
    pub vscode: bool,
    /// the shortshift WSL distribution is registered
    pub distro: bool,
    /// a rootfs tarball lies beside shortshift.exe (offline installs)
    pub rootfs_beside: bool,
    /// image tarballs lie beside shortshift.exe (offline installs)
    pub images_beside: bool,
}

/// One file setup downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetch {
    UsbipdMsi,
    /// an editor's installer
    Editor(Editor),
    SurferZip,
    Rootfs,
    /// the default toolchain's image tarballs (index into [`default_tarballs`])
    Image(usize),
}

/// Everything setup downloads, all started at once at the beginning. Before a restart they
/// land on the Windows disk and the resumed setup uses them. With the distribution already
/// registered (setup run again) the toolchain's files are left to `shortshift update`,
/// which knows what that system has.
pub fn fetches(c: &Choices, h: &Have, images: usize) -> Vec<Fetch> {
    let mut v = Vec::new();
    if c.usbipd && !h.usbipd {
        v.push(Fetch::UsbipdMsi);
    }
    for e in c.editors() {
        let have = match e {
            Editor::Codium => h.codium,
            Editor::VsCode => h.vscode,
        };
        if !have {
            v.push(Fetch::Editor(e));
        }
    }
    // Surfer is the standalone app (the editor's waveform viewer is Vaporview)
    if c.surfer {
        v.push(Fetch::SurferZip);
    }
    if !h.distro && !h.rootfs_beside {
        v.push(Fetch::Rootfs);
    }
    // Fetch the default openxc7 image set beside WSL; optional opensstore installs from
    // its release assets after the Linux system starts.
    if c.openxc7 && !h.distro && !h.images_beside {
        v.extend((0..images).map(Fetch::Image));
    }
    v
}

impl Fetch {
    /// Needed only once WSL is there: on a PC without WSL it starts when WSL's install is
    /// done, so it does not share the line with WSL's own download (the restart comes
    /// sooner). The extras' installers start at once: the restart waits for them.
    pub fn waits_for_wsl(self) -> bool {
        matches!(self, Fetch::Rootfs | Fetch::Image(_))
    }
}

/// One image tarball the default toolchain loads, from `modules/images.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tarball {
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

/// The pins `shortshift install openxc7` loads on amd64: the base, openxc7 image, and
/// the Basys3's (xc7a50t) himbaechel chipdb.
fn default_pin(key: &str) -> bool {
    key == "base"
        || key == "openxc7"
        || (key.starts_with("chipdb-hb-") && key.ends_with("-xc7a50t"))
}

/// The default toolchain's amd64 tarballs, read from images.toml's
/// `[<pin>.tarball.amd64]` tables (file, sha256, size).
pub fn default_tarballs(images_toml: &str) -> Vec<Tarball> {
    let mut out = Vec::new();
    let mut cur: Option<Tarball> = None;
    let flush = |t: Option<Tarball>, out: &mut Vec<Tarball>| {
        if let Some(t) = t.filter(|t| !t.file.is_empty() && t.sha256.len() == 64) {
            out.push(t);
        }
    };
    for line in images_toml.lines() {
        let l = line.trim();
        if let Some(h) = l.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            flush(cur.take(), &mut out);
            if let Some(key) = h.strip_suffix(".tarball.amd64")
                && default_pin(key)
            {
                cur = Some(Tarball { file: String::new(), sha256: String::new(), size: 0 });
            }
            continue;
        }
        let Some(t) = cur.as_mut() else { continue };
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "file" => t.file = v.to_string(),
            "sha256" => t.sha256 = v.to_string(),
            "size" => t.size = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    flush(cur, &mut out);
    out
}

#[cfg(test)]
#[path = "tests/plan_tests.rs"]
mod tests;
