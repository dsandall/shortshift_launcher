//! Where setup's output goes: always to the log file (%LOCALAPPDATA%\shortshift\setup.log),
//! and to the console or, in the installer GUI, to its step list and terminal pane. Every
//! command setup runs is echoed (`$ …`) and its output streamed line by line, so the GUI's
//! terminal shows exactly what happens behind the scenes.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use crate::plan::{State, Task};

pub enum Event {
    /// The rows setup will show, in order.
    Plan(Vec<Task>),
    /// A row's new state, with the title it shows from now on.
    Row(Task, State, String),
    Line(String),
    /// Setup's core finished: Ok(reboot_needed) or the error. Extras may still run.
    Done(Result<bool, String>),
}

static GUI: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();
static START: OnceLock<std::time::Instant> = OnceLock::new();
static LOG: Mutex<Option<std::fs::File>> = Mutex::new(None);

pub fn attach_gui(tx: Sender<Event>) {
    let _ = GUI.set(Mutex::new(tx));
}

pub fn gui() -> bool {
    GUI.get().is_some()
}

pub fn send(e: Event) {
    if let Some(tx) = GUI.get() {
        let _ = tx.lock().expect("gui channel").send(e);
    }
}

#[cfg(test)]
pub fn log_path() -> PathBuf {
    tests::test_log_path()
}

#[cfg(not(test))]
pub fn log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("shortshift").join("setup.log")
}

fn to_log(line: &str) {
    let mut g = LOG.lock().expect("log lock");
    if g.is_none() {
        let p = log_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        *g = std::fs::OpenOptions::new().create(true).append(true).open(p).ok();
    }
    if let Some(f) = g.as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

pub fn say(line: &str) {
    for l in line.split('\n') {
        to_log(l);
        if gui() {
            send(Event::Line(l.to_string()));
        } else {
            println!("{l}");
        }
    }
}

/// To the log file only (the GUI shows the same content its own way).
pub fn log_only(text: &str) {
    for l in text.split('\n') {
        to_log(l);
    }
}

/// The rows setup will show (the window lists them; the console has no list).
pub fn plan(tasks: Vec<Task>) {
    let _ = START.set(std::time::Instant::now());
    send(Event::Plan(tasks));
}

/// A row changes state: in the window its dot, on the console and in the log a line.
pub fn row(t: Task, st: State, title: &str) {
    let line = match st {
        State::Pending => return send(Event::Row(t, st, title.to_string())),
        State::Running => format!("\n== {title}"),
        State::Done => format!("-- done: {title}"),
        State::Skipped => format!("-- not installed: {title}"),
        State::Failed => format!("-- failed: {title}"),
    };
    // the log stamps each row with the time since setup started (for timing a run)
    let secs = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    to_log(&format!("{line}  [{}:{:02}]", secs / 60, secs % 60));
    if gui() {
        send(Event::Row(t, st, title.to_string()));
    } else {
        println!("{line}");
    }
}

#[macro_export]
macro_rules! say {
    ($($t:tt)*) => { $crate::report::say(&format!($($t)*)) };
}

/// Remove every complete line from `pending` and return them (progress bars use \r too).
/// UTF-16LE input is detected the same way `wsl::decode_wsl_output` does and split on
/// 2-byte units, so '\n' (0x0A 0x00) is never cut at its high byte; a BOM unit (0xFEFF)
/// is dropped by the decoder and never appears in a line. Lines are decoded, their trailing
/// CR/LF trimmed and blank lines dropped; the trailing partial line stays in `pending`.
pub(crate) fn split_lines(pending: &mut Vec<u8>) -> Vec<String> {
    let utf16 = pending.len() >= 2 && (pending[1] == 0 || pending.starts_with(&[0xff, 0xfe]));
    let mut lines = Vec::new();
    if utf16 {
        loop {
            let complete = pending.len() & !1;
            let mut end = None;
            let mut offset = 0usize;
            while offset + 1 < complete {
                let unit = u16::from_le_bytes([pending[offset], pending[offset + 1]]);
                if unit == 0x000a || unit == 0x000d {
                    end = Some(offset + 2);
                    break;
                }
                offset += 2;
            }
            let Some(end) = end else { break };
            let line: Vec<u8> = pending.drain(..end).collect();
            let text = crate::wsl::decode_wsl_output(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if !text.trim().is_empty() {
                lines.push(text.to_string());
            }
        }
    } else {
        while let Some(i) = pending.iter().position(|&b| b == b'\n' || b == b'\r') {
            let line: Vec<u8> = pending.drain(..=i).collect();
            let text = crate::wsl::decode_wsl_output(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if !text.trim().is_empty() {
                lines.push(text.to_string());
            }
        }
    }
    lines
}

/// Append read bytes to `pending` and stream every complete line through `say`; the
/// trailing partial line is decoded and said when the stream ends.
fn pump(mut r: impl Read) {
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        for line in split_lines(&mut pending) {
            say(&line);
        }
    }
    if !pending.is_empty() {
        let text = crate::wsl::decode_wsl_output(&pending).trim_end().to_string();
        if !text.trim().is_empty() {
            say(&text);
        }
    }
}

/// In the installer window, start console programs (wsl.exe, powershell, winget, usbipd)
/// without a console window of their own: double-clicked, this exe has freed its console,
/// so Windows would give each child a new one. Their output reaches the log through pipes.
/// From a terminal (the forwarder) this does nothing: children share that console.
pub fn hidden(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    if gui() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// `Command::status` with the command echoed and its output streamed through `say`.
pub trait Logged {
    fn status_logged(&mut self) -> std::io::Result<ExitStatus>;
}

impl Logged for Command {
    fn status_logged(&mut self) -> std::io::Result<ExitStatus> {
        let shown: Vec<String> = std::iter::once(self.get_program())
            .chain(self.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        say(&format!("$ {}", shown.join(" ")));
        if gui() {
            self.stdin(Stdio::null()); // no console to read from (see spawn_detached)
        }
        hidden(self);
        let mut child = self.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let out = child.stdout.take().map(|o| std::thread::spawn(move || pump(o)));
        let err = child.stderr.take().map(|e| std::thread::spawn(move || pump(e)));
        let st = child.wait()?;
        for t in [out, err].into_iter().flatten() {
            let _ = t.join();
        }
        Ok(st)
    }
}

/// Start a program and leave it running (Explorer, a terminal, shutdown.exe), with no stdio
/// of ours: double-clicked, this exe has freed its console, and children that inherit the
/// stale console handles fail to start. A failure is logged instead of dropped.
pub fn spawn_detached(mut c: Command) {
    let what = c.get_program().to_string_lossy().into_owned();
    hidden(&mut c);
    keep_std_handles_from_children();
    if let Err(e) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        say(&format!("cannot start {what}: {e}"));
    }
}

/// Rust spawns with handle inheritance on, so every child (and anything it leaves running)
/// would also inherit this process's stdout/stderr when they are pipes (`shortshift flash | ...`, a WSL
/// caller): the pipe then stays open as long as such a child lives, and the reader waits.
/// Clearing the flag on the originals is safe for later children: `Stdio::inherit`
/// hands them an inheritable duplicate.
pub fn keep_std_handles_from_children() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation};
        use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: plain Win32 calls on this process's own standard handles
            unsafe {
                let h = GetStdHandle(id);
                if !h.is_null() && h != INVALID_HANDLE_VALUE {
                    SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/report_tests.rs"]
mod tests;
