//! `shortshift usbip-relay <busid>` (hidden): the Linux end of the board's USB route that
//! does not use the network.
//!
//! `usbipd attach --wsl` has the Linux system's usbip client connect to Windows on TCP
//! 3240 over WSL's virtual network adapter. A managed computer's firewall can drop that
//! connection: to Windows it arrives from another subnet. This route avoids the adapter.
//! shortshift.exe's `usb-tunnel` connects to usbipd-win on Windows' own loopback and runs
//! this command as root through `wsl.exe`; the bytes travel over the command's stdin and
//! stdout, which WSL carries on its own socket, not the network.
//!
//! Here, `usbip attach` connects to a listener on this system's loopback, and this command
//! copies between that connection and stdin/stdout. Once attached, the kernel keeps the
//! connection, so this command runs until the board is detached or unplugged; that also
//! keeps the WSL system running while the board is attached.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::process::{Command, Stdio};

/// A usbipd-win bus id (`2-3`, `1-10`): digits, one dash, digits.
pub fn valid_busid(b: &str) -> bool {
    let mut parts = b.split('-');
    let num = |p: Option<&str>| p.is_some_and(|s| !s.is_empty() && s.len() <= 3 && s.bytes().all(|c| c.is_ascii_digit()));
    num(parts.next()) && num(parts.next()) && parts.next().is_none()
}

/// Copy `r` to `w` until `r` ends, flushing every chunk (usbip is request and reply: a
/// buffered half-message would stall it). Returns the byte count.
pub fn pump(mut r: impl Read, mut w: impl Write) -> std::io::Result<u64> {
    let mut buf = [0u8; 64 * 1024];
    let mut n = 0u64;
    loop {
        let k = match r.read(&mut buf) {
            Ok(0) => return Ok(n),
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        w.write_all(&buf[..k])?;
        w.flush()?;
        n += k as u64;
    }
}

pub fn run(busid: &str) -> Result<i32, String> {
    if !valid_busid(busid) {
        return Err(format!("not a USB bus id: {busid:?}"));
    }
    let find = || ["/usr/sbin/usbip", "/usr/bin/usbip"].into_iter().find(|p| std::path::Path::new(p).is_file());
    if find().is_none() {
        // Linux systems set up before 0.1.7 lack it until shortshift.exe's update repair
        // runs (a failed apt-get there is not fatal): add it here (root already), once
        eprintln!("[usbip-relay] adding usbip to the shortshift Linux system (once)");
        let _ = Command::new("sh")
            .args(["-c", "apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends usbip"])
            .stdin(Stdio::null())
            .stdout(Stdio::from(std::io::stderr()))
            .status();
    }
    let usbip = find().ok_or("usbip is missing from the shortshift Linux system and could not be installed (apt-get needs the network)")?;
    // WSL's kernel has vhci-hcd built in or as a module; usbip attach needs it loaded
    let _ = Command::new("modprobe").arg("vhci-hcd").stderr(Stdio::null()).status();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("cannot listen on loopback: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let relay = std::thread::spawn(move || -> Result<(), String> {
        let (sock, _) = listener.accept().map_err(|e| e.to_string())?;
        let _ = sock.set_nodelay(true);
        let back = sock.try_clone().map_err(|e| e.to_string())?;
        // Windows -> the kernel; when Windows closes, close our side so the kernel detaches
        let inbound = std::thread::spawn(move || {
            let _ = pump(std::io::stdin().lock(), &back);
            let _ = back.shutdown(Shutdown::Write);
        });
        // the kernel -> Windows, until the kernel drops the connection
        let _ = pump(&sock, std::io::stdout().lock());
        drop(inbound); // stdin may stay open; the process exits when this side ends
        Ok(())
    });
    // stdout carries the USB traffic: usbip's own messages go to stderr (shortshift.exe's log)
    let st = Command::new(usbip)
        .args(["--tcp-port", &port.to_string(), "attach", "-r", "127.0.0.1", "-b", busid])
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()))
        .status()
        .map_err(|e| format!("cannot run {usbip}: {e}"))?;
    if !st.success() {
        return Err(format!("usbip attach -b {busid} through the relay failed ({st})"));
    }
    eprintln!("[usbip-relay] board {busid} attached through WSL interop");
    let _ = relay.join();
    eprintln!("[usbip-relay] board {busid} detached");
    Ok(0)
}

#[cfg(test)]
#[path = "tests/usbip_relay_tests.rs"]
mod tests;
