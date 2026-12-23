//! `shortshift.exe usb-tunnel <busid>` (hidden): the board's USB to the Linux system
//! without the network.
//!
//! `usbipd attach --wsl` has the Linux system connect back to usbipd-win on TCP 3240
//! across WSL's virtual network adapter; to Windows that connection comes from another
//! subnet, and a managed computer's firewall may drop it. This process connects to usbipd-win
//! on Windows' own loopback instead (the firewall does not filter loopback) and starts the
//! Linux launcher's `usbip-relay` as root through `wsl.exe`. Their stdin and stdout carry
//! the usbip connection over WSL's own channel, not the network adapter.
//!
//! `attach-board` starts it detached and waits for usbipd-win to list the board as Attached.
//! It runs as long as the board stays attached (the kernel in WSL keeps the connection), and
//! its log (usbip's messages) is the reason `attach-board` reports when it fails.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// usbipd-win's port, on this computer's loopback.
pub fn usbipd_addr() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 3240))
}

/// Whether usbipd-win answers on loopback (its service runs and listens).
pub fn usbipd_answers() -> bool {
    TcpStream::connect_timeout(&usbipd_addr(), Duration::from_secs(3)).is_ok()
}

/// The last `n` non-empty lines of `text`, joined with "; " (a log's reason, in one line).
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("; ")
}

/// The tunnel itself (the detached process): copy between usbipd-win and the Linux relay
/// until either side closes.
pub fn run(distro: &str, busid: &str) -> Result<i32, String> {
    let sock = TcpStream::connect_timeout(&usbipd_addr(), Duration::from_secs(5))
        .map_err(|e| format!("cannot reach usbipd-win on 127.0.0.1:3240: {e}"))?;
    let _ = sock.set_nodelay(true);
    // stderr is the log file attach-board gave this process
    let mut child = Command::new("wsl.exe")
        .args(["-d", distro, "-u", "root", "--exec", "/usr/local/bin/shortshift", "usbip-relay", busid])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    let (mut to_linux, mut from_linux) = (child.stdin.take().ok_or("no stdin")?, child.stdout.take().ok_or("no stdout")?);
    let mut up = sock.try_clone().map_err(|e| e.to_string())?;
    let mut down = sock;
    // pipes and sockets are unbuffered here: io::copy writes each chunk as it arrives
    let t = std::thread::spawn(move || {
        let _ = std::io::copy(&mut up, &mut to_linux);
        // usbipd-win closed: end the relay's stdin so Linux detaches
    });
    let _ = std::io::copy(&mut from_linux, &mut down);
    let _ = down.shutdown(Shutdown::Both);
    let _ = t.join();
    let st = child.wait().map_err(|e| e.to_string())?;
    Ok(st.code().unwrap_or(1))
}

/// Start `usb-tunnel` detached from this console and any job WSL interop runs us in, so it
/// outlives `attach-board`; its stderr goes to `log`.
pub fn start(busid: &str, log: &Path) -> Result<Child, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    crate::report::keep_std_handles_from_children();
    let spawn = |breakaway: bool| {
        let log = std::fs::File::create(log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
        let mut c = Command::new(&me);
        c.args(["usb-tunnel", busid]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
            let flags = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
            c.creation_flags(if breakaway { flags | CREATE_BREAKAWAY_FROM_JOB } else { flags });
        }
        #[cfg(not(windows))]
        let _ = breakaway;
        c.spawn().map_err(|e| format!("cannot start the USB tunnel: {e}"))
    };
    // a job that forbids breakaway refuses the flag; then start it inside the job
    spawn(true).or_else(|_| spawn(false))
}

/// `c` with its output streaming through, killed after `secs`. The output goes through
/// pipes of its own, copied on threads that are left behind on a timeout: a killed
/// `usbipd attach --wsl` leaves its `wsl.exe` running `usbip attach` until that gives up
/// (about 100 s), and with our stdout it would keep a caller reading it waiting as long.
pub fn status_within(mut c: Command, secs: u64) -> Result<std::process::ExitStatus, String> {
    use std::sync::mpsc;
    use std::time::Instant;
    crate::report::keep_std_handles_from_children();
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (done, copied) = mpsc::channel();
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let tx = done.clone();
    std::thread::spawn(move || {
        if let Some(o) = out {
            let _ = forward(o, io::stdout());
        }
        let _ = tx.send(());
    });
    std::thread::spawn(move || {
        if let Some(e) = err {
            let _ = forward(e, io::stderr());
        }
        let _ = done.send(());
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                // its last lines, unless a leftover child of its own holds the pipes open
                for _ in 0..2 {
                    let _ = copied.recv_timeout(Duration::from_secs(2));
                }
                return Ok(st);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(250)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("did not finish within {secs} seconds"));
            }
        }
    }
}

/// Copies `r` to `w` as it arrives (line by line output must not wait for a full buffer).
fn forward(mut r: impl Read, mut w: impl Write) -> io::Result<()> {
    let mut buf = [0u8; 4096];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        w.write_all(&buf[..n])?;
        w.flush()?;
    }
}

#[cfg(test)]
#[path = "tests/usb_tunnel_tests.rs"]
mod tests;
