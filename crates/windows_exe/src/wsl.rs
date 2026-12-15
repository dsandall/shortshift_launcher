//! Pure helpers for the Windows front end: path translation, wsl.exe output parsing,
//! wsl.conf editing, usbipd output parsing. No process calls, so they test on any host.

/// `C:\a\b` or `C:/a/b` -> `/mnt/c/a/b`; `\\wsl$\<distro>\x` or `\\wsl.localhost\<distro>\x`
/// -> `/x`. Anything else (relative paths, flags, plain words) -> None.
pub fn win_to_wsl(p: &str) -> Option<String> {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        let rest = p[3..].replace('\\', "/");
        return Some(format!("/mnt/{}/{}", (b[0] as char).to_ascii_lowercase(), rest.trim_end_matches('/'))
            .trim_end_matches('/')
            .to_string());
    }
    for prefix in [r"\\wsl$\", r"\\wsl.localhost\"] {
        if let Some(rest) = p.strip_prefix(prefix) {
            let rest = rest.replace('\\', "/");
            let path = rest.split_once('/').map_or("", |(_, r)| r);
            return Some(format!("/{path}"));
        }
    }
    None
}

/// Translate every argument that is an absolute Windows path, including `--opt=C:\x`.
pub fn translate_args(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| {
            if let Some(t) = win_to_wsl(a) {
                return t;
            }
            if let Some((k, v)) = a.split_once('=')
                && k.starts_with("--")
                && let Some(t) = win_to_wsl(v)
            {
                return format!("{k}={t}");
            }
            a.clone()
        })
        .collect()
}

/// wsl.exe writes UTF-16LE (with or without a BOM); decode to lines, NULs dropped.
pub fn decode_wsl_output(bytes: &[u8]) -> String {
    let looks_utf16 = bytes.len() >= 2 && (bytes[1] == 0 || bytes.starts_with(&[0xff, 0xfe]));
    if !looks_utf16 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .filter(|&u| u != 0xfeff)
        .collect();
    String::from_utf16_lossy(&units).replace('\0', "")
}

/// Distro names from `wsl.exe -l -q`.
pub fn parse_distros(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// A Linux user name for a Windows user name: lowercase, [a-z0-9_-], starting with a
/// letter or `_`, at most 32 chars; `user` when nothing usable is left.
pub fn linux_user(windows_user: &str) -> String {
    let mut s: String = windows_user
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if !s.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
        s.insert(0, '_');
    }
    s.truncate(32);
    if s.trim_matches('_').is_empty() { "user".into() } else { s }
}

/// `existing` /etc/wsl.conf with `[boot] systemd=true` and `[user] default=<user>` set,
/// other content kept. Returns (new text, changed).
pub fn wsl_conf(existing: &str, user: &str) -> (String, bool) {
    let mut out = existing.to_string();
    let mut changed = false;
    for (section, key, value) in [("boot", "systemd", "true".to_string()), ("user", "default", user.to_string())] {
        let (next, c) = set_ini(&out, section, key, &value);
        out = next;
        changed |= c;
    }
    (out, changed)
}

fn set_ini(text: &str, section: &str, key: &str, value: &str) -> (String, bool) {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = format!("[{section}]");
    let start = lines.iter().position(|l| l.trim().eq_ignore_ascii_case(&header));
    let Some(start) = start else {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(format!("{key}={value}"));
        return (lines.join("\n") + "\n", true);
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    for l in &mut lines[start + 1..end] {
        if let Some((k, v)) = l.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            if v.trim() == value {
                return (lines.join("\n") + "\n", false);
            }
            *l = format!("{key}={value}");
            return (lines.join("\n") + "\n", true);
        }
    }
    lines.insert(end, format!("{key}={value}"));
    (lines.join("\n") + "\n", true)
}

/// The bus id and state of the first device with `vid:pid` in `usbipd list` output
/// (`BUSID  VID:PID    DEVICE ...  STATE`).
pub fn usbipd_find(list: &str, vid_pid: &str) -> Option<(String, String)> {
    list.lines().find_map(|l| {
        let mut cols = l.split_whitespace();
        let busid = cols.next()?;
        let vp = cols.next()?;
        if !vp.eq_ignore_ascii_case(vid_pid) || !busid.contains('-') {
            return None;
        }
        let state = l.rsplit("  ").next().unwrap_or("").trim().to_string();
        Some((busid.to_string(), state))
    })
}

/// `s` as a PowerShell single-quoted string literal (`'` doubled).
pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A PowerShell array for `Start-Process -ArgumentList`. Start-Process joins the elements
/// with spaces and adds no quotes, so an element with a space (a path under
/// `C:\Users\First Last`) is wrapped in double quotes, or the program gets it split.
pub fn ps_argument_list(args: &[&str]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() || a.chars().any(char::is_whitespace) {
                ps_quote(&format!("\"{a}\""))
            } else {
                ps_quote(a)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Whether a failed WSL command says the virtual machine platform is not running yet, which
/// a restart after installing WSL fixes.
pub fn needs_restart(output: &str) -> bool {
    ["HCS_E_SERVICE_NOT_AVAILABLE", "required feature is not installed", "WSL_E_VM_MODE_INVALID_STATE"]
        .iter()
        .any(|m| output.contains(m))
}

#[cfg(test)]
#[path = "tests/wsl_tests.rs"]
mod tests;
