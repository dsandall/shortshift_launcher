//! `shortshift.exe lsp slang`: the language server for VSCodium on Windows.
//!
//! VSCodium runs on Windows and names project files by their Windows network path
//! (`file://wsl.localhost/shortshift/home/...`); the server runs in the Linux system,
//! where the same files are `file:///home/...`. This relay passes the editor's LSP
//! messages to `shortshift lsp slang` in the distribution and rewrites every file URI
//! (and the Windows paths `rootPath` uses) one way in, the other way out. It rewrites any
//! JSON string with the prefix, not chosen fields, so new message types need no change.
//! Files outside the Linux system (C:\...) are passed through unchanged.

use std::io::{BufRead, BufReader, Write};

/// The two names Windows gives the WSL file share.
const HOSTS: [&str; 2] = ["wsl.localhost", "wsl$"];

/// A Windows view of a file in `distro` → the Linux view, if it is one.
/// `file://wsl.localhost/shortshift/home/a.sv` → `file:///home/a.sv`;
/// `\\wsl.localhost\shortshift\home\a` → `/home/a`.
pub fn to_linux(s: &str, distro: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let d = distro.to_ascii_lowercase();
    for host in HOSTS {
        for h in [host.to_string(), host.replace('$', "%24")] {
            let uri = format!("file://{h}/{d}");
            if lower.starts_with(&uri) && rest_is_path(&lower[uri.len()..]) {
                let rest = &s[uri.len()..];
                return Some(format!("file://{}", if rest.is_empty() { "/" } else { rest }));
            }
        }
        let unc = format!("\\\\{host}\\{d}");
        if lower.starts_with(&unc) && rest_is_path_win(&lower[unc.len()..]) {
            let rest = s[unc.len()..].replace('\\', "/");
            return Some(if rest.is_empty() { "/".into() } else { rest });
        }
    }
    None
}

fn rest_is_path(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with('/')
}

fn rest_is_path_win(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with('\\')
}

/// A Linux file URI → the Windows view through `host` (the name the editor used).
/// `file:///home/a.sv` → `file://wsl.localhost/shortshift/home/a.sv`.
pub fn to_windows(s: &str, distro: &str, host: &str) -> Option<String> {
    let rest = s.strip_prefix("file:///")?;
    Some(format!("file://{host}/{distro}/{rest}"))
}

/// Rewrite every string in `v` that `f` maps.
pub fn rewrite(v: &mut serde_json::Value, f: &dyn Fn(&str) -> Option<String>) {
    match v {
        serde_json::Value::String(s) => {
            if let Some(n) = f(s) {
                *s = n;
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| rewrite(x, f)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|x| rewrite(x, f)),
        _ => {}
    }
}

/// The share name the editor used for the distribution (`wsl.localhost` or `wsl$`), from
/// the first message that names one; `wsl.localhost` until then.
pub fn host_in(body: &str, distro: &str) -> Option<&'static str> {
    let lower = body.to_ascii_lowercase();
    let d = distro.to_ascii_lowercase();
    if lower.contains(&format!("file://wsl.localhost/{d}")) || lower.contains(&format!("\\\\wsl.localhost\\\\{d}")) {
        return Some("wsl.localhost");
    }
    if lower.contains(&format!("file://wsl%24/{d}")) || lower.contains(&format!("file://wsl$/{d}")) || lower.contains(&format!("\\\\wsl$\\\\{d}")) {
        return Some("wsl$");
    }
    None
}

/// One LSP message body (`None` at the end of the stream).
pub fn read_frame(r: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut len = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if len.is_some() {
                break;
            }
            continue; // stray blank line before the headers
        }
        if let Some(v) = line.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")).map(|(_, v)| v.trim()) {
            len = v.parse::<usize>().ok();
        }
    }
    let mut body = vec![0; len.unwrap_or(0)];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(w: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(body)?;
    w.flush()
}

/// A message body with every matching string rewritten; bodies that are not JSON pass
/// through unchanged.
pub fn map_body(body: &[u8], f: &dyn Fn(&str) -> Option<String>) -> Vec<u8> {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(mut v) => {
            rewrite(&mut v, f);
            serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec())
        }
        Err(_) => body.to_vec(),
    }
}

/// The Linux folder to start the server in, from the editor's `initialize` message:
/// its first workspace folder, else rootUri, else rootPath.
pub fn workspace_dir(initialize: &serde_json::Value, distro: &str) -> Option<String> {
    let p = &initialize["params"];
    let uri = p["workspaceFolders"][0]["uri"].as_str().or(p["rootUri"].as_str());
    if let Some(u) = uri.and_then(|u| to_linux(u, distro)) {
        return Some(percent_decode(u.strip_prefix("file://")?));
    }
    p["rootPath"].as_str().and_then(|r| to_linux(r, distro))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(x);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Run the relay: read `initialize`, start `shortshift lsp slang` in the distribution
/// in the workspace folder, then pass messages both ways until either side closes.
pub fn run(distro: &str, user: &str) -> Result<i32, String> {
    let stdin = std::io::stdin();
    let mut from_editor = BufReader::new(stdin.lock());
    let first = read_frame(&mut from_editor).map_err(|e| e.to_string())?.ok_or("no initialize message")?;
    let text = String::from_utf8_lossy(&first).into_owned();
    let host = host_in(&text, distro).unwrap_or("wsl.localhost");
    let init: serde_json::Value = serde_json::from_slice(&first).map_err(|e| format!("initialize is not JSON: {e}"))?;
    let dir = workspace_dir(&init, distro).ok_or(
        "open the project from the shortshift Linux system (\\\\wsl.localhost\\shortshift\\...); \
         the Verilog language server runs there",
    )?;
    let script = "docker info >/dev/null 2>&1 || { for i in $(seq 60); do docker info >/dev/null 2>&1 && break; sleep 1; done; }; \
                  exec /usr/local/bin/shortshift lsp slang";
    let mut child = std::process::Command::new("wsl.exe")
        .args(["-d", distro, "-u", user, "--cd", &dir, "--exec", "/bin/sh", "-c", script])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    let mut to_server = child.stdin.take().ok_or("no server stdin")?;
    let mut from_server = BufReader::new(child.stdout.take().ok_or("no server stdout")?);
    let d_in = distro.to_string();
    let inbound = move |s: &str| to_linux(s, &d_in);
    write_frame(&mut to_server, &map_body(&first, &inbound)).map_err(|e| e.to_string())?;
    let d_out = distro.to_string();
    let out = std::thread::spawn(move || {
        let outbound = |s: &str| to_windows(s, &d_out, host);
        let mut stdout = std::io::stdout().lock();
        while let Ok(Some(body)) = read_frame(&mut from_server) {
            if write_frame(&mut stdout, &map_body(&body, &outbound)).is_err() {
                break;
            }
        }
    });
    while let Ok(Some(body)) = read_frame(&mut from_editor) {
        if write_frame(&mut to_server, &map_body(&body, &inbound)).is_err() {
            break;
        }
    }
    drop(to_server); // the server sees end of input and exits
    let _ = out.join();
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
#[path = "tests/lsp_relay_tests.rs"]
mod tests;
