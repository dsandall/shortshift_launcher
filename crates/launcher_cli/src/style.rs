//! Terminal styling for the launcher's own reports (doctor, help-adjacent text).
//!
//! Color and the ✓ ✗ · marks only when stdout is a terminal, `NO_COLOR` is unset and
//! `TERM` is not `dumb`; piped output (the Windows setup's log, CI, `| less`) stays plain
//! ASCII. `CLICOLOR_FORCE=1` forces color on. Every terminal the launcher meets (GNOME
//! Terminal, Konsole, kitty, macOS Terminal, iTerm2, Windows Terminal through WSL) speaks
//! these SGR codes.

use std::io::IsTerminal;
use std::sync::OnceLock;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        decide(
            std::io::stdout().is_terminal(),
            std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
            std::env::var("TERM").ok().as_deref(),
            std::env::var("CLICOLOR_FORCE").ok().as_deref(),
        )
    })
}

/// The color decision, separated out for tests.
pub fn decide(tty: bool, no_color: bool, term: Option<&str>, force: Option<&str>) -> bool {
    if no_color {
        return false;
    }
    if force.is_some_and(|f| !f.is_empty() && f != "0") {
        return true;
    }
    tty && term != Some("dumb")
}

fn paint(code: &str, s: &str) -> String {
    if enabled() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}

pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn cyan(s: &str) -> String {
    paint("36", s)
}

/// Live display (the build's spinner line): on a terminal whose TERM is not `dumb`.
/// Independent of colour: NO_COLOR keeps the motion, uncoloured.
pub fn interactive() -> bool {
    std::io::stderr().is_terminal() && std::io::stdout().is_terminal() && std::env::var("TERM").ok().as_deref() != Some("dumb")
}

/// The closing line of a build or sim: `[build] done: build/x/top.bit (log: build/x/build.log)`,
/// "done:" green and the paths cyan on a terminal; exactly that text otherwise.
pub fn done_line(kind: &str, result: Option<&str>, details: &[(&str, &str)]) -> String {
    let what = result.map(|r| format!(" {}", cyan(r))).unwrap_or_default();
    let more: Vec<String> = details.iter().map(|(k, v)| format!("{k}: {}", cyan(v))).collect();
    format!("{} {}{what} {}", dim(&format!("[{kind}]")), green(if result.is_some() { "done:" } else { "done" }), dim(&format!("({})", more.join(", "))))
}

/// Status marks: ✓ ✗ · on a terminal, ok / !! / -- otherwise.
pub fn mark_ok() -> String {
    if enabled() { green("✓") } else { "ok".into() }
}
pub fn mark_bad() -> String {
    if enabled() { red("✗") } else { "!!".into() }
}
pub fn mark_skip() -> String {
    if enabled() { dim("·") } else { "--".into() }
}

#[cfg(test)]
#[path = "tests/style_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/user_text_tests.rs"]
mod user_text_tests;
