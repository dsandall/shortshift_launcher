//! `shortshift flash`: load a built bitstream over JTAG with openFPGALoader.
//!
//! The target is generic: an openFPGALoader `--board`, or a `--cable` (openFPGALoader then
//! finds the device on the JTAG chain), plus any further openFPGALoader arguments.
//!
//! Boards in the embedded table get a die adaptation: the A50T examples build for
//! xc7a50t, but the Basys3 die reports the xc7a35t IDCODE and rejects a 50t-headed
//! stream. Same silicon, so flashing writes a patched TEMP COPY (IDCODE word + the
//! equal-length ascii part string) and never touches the artifact. Unknown IDCODEs
//! refuse. The table is the HIL harness's `idcode_equiv.json`, embedded.
//!
//! The programmer is openFPGALoader: the host's when it is on PATH, else (Linux only) the
//! one in an installed toolchain image, with the USB bus passed through. Docker on macOS
//! and Windows cannot reach USB, so there the host binary is required.
//!
//! In the shortshift WSL system the board is on the Windows side until usbipd-win attaches
//! it. When no programmer is visible, flash runs the Windows `shortshift.exe attach-board`
//! (its path is recorded by setup in [`WINDOWS_EXE_RECORD`]: the distro does not put
//! Windows' PATH on its own), then flashes.

use crate::ShortshiftHome;
use crate::toolchain_stubs::Toolchains;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const TABLE: &str = include_str!("idcode_equiv.json");
/// The FTDI FT2232 programmer on Digilent boards (Basys3), as sysfs spells it.
const PROGRAMMER_VID: &str = "0403";
const PROGRAMMER_PID: &str = "6010";
/// Written by shortshift.exe's setup in its WSL system: the Windows path of the exe.
pub const WINDOWS_EXE_RECORD: &str = "/etc/shortshift/windows-exe";
const IDCODE_CMD: [u8; 4] = [0x30, 0x01, 0x80, 0x01];

#[derive(Deserialize)]
struct Table {
    boards: BTreeMap<String, Board>,
    equivalences: Vec<Equiv>,
}

#[derive(Deserialize)]
struct Board {
    die_idcode: String,
}

#[derive(Deserialize, Clone)]
struct Equiv {
    from_idcode: String,
    to_idcode: String,
    from_part: String,
    to_part: String,
}

fn table() -> Table {
    serde_json::from_str(TABLE).expect("embedded idcode table parses")
}

fn find(bits: &[u8], needle: &[u8]) -> Option<usize> {
    bits.windows(needle.len()).position(|w| w == needle)
}

pub fn read_idcode(bits: &[u8]) -> Option<String> {
    let i = find(bits, &IDCODE_CMD)?;
    let w = bits.get(i + 4..i + 8)?;
    Some(w.iter().map(|b| format!("{b:02x}")).collect())
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("table hex"))
        .collect()
}

/// What to flash for `board`: `None` = the stream as built (it matches the die, has no
/// IDCODE write, or the board is not in the table); `Some(bytes)` = a same-die patched
/// copy. A known board whose die the stream does not match = error.
pub fn adapt(bits: &[u8], board: &str) -> Result<Option<Vec<u8>>, String> {
    let t = table();
    let Some(die) = t.boards.get(board).map(|b| &b.die_idcode) else {
        return Ok(None);
    };
    let Some(id) = read_idcode(bits) else {
        return Ok(None);
    };
    if &id == die {
        return Ok(None);
    }
    let Some(eq) = t
        .equivalences
        .iter()
        .find(|e| e.from_idcode == id && &e.to_idcode == die)
    else {
        return Err(format!(
            "bitstream IDCODE {id} is not the {board} die ({die}) and no same-die \
             equivalence is known; refusing to flash a stream the device would reject"
        ));
    };
    let i = find(bits, &IDCODE_CMD).expect("found above");
    let mut out = bits.to_vec();
    out[i + 4..i + 8].copy_from_slice(&hex(&eq.to_idcode));
    let (src, dst) = (eq.from_part.as_bytes(), eq.to_part.as_bytes());
    assert_eq!(src.len(), dst.len(), "equivalence part strings differ in length");
    let mut j = 0;
    while let Some(k) = find(&out[j..], src) {
        out[j + k..j + k + src.len()].copy_from_slice(dst);
        j += k + src.len();
    }
    println!(
        "[flash] IDCODE {}->{} ({id}->{die}, same die): flashing a patched temp copy",
        eq.from_part.split("cpg").next().unwrap_or(""),
        eq.to_part.split("cpg").next().unwrap_or("")
    );
    Ok(Some(out))
}

/// The newest `.bit` one toolchain built: under the project's `build/<toolchain>*/`
/// (`build/vivado/`, `build/opensstore/`, `build/opensstore-bind/`, ...).
pub fn newest_bitstream_of(project: &Path, toolchain: &str) -> Option<PathBuf> {
    let rd = fs::read_dir(project.join("build")).ok()?;
    rd.flatten()
        .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with(toolchain))
        .filter_map(|e| newest_bitstream_under(&e.path()))
        .max_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
}

fn newest_bitstream_under(dir: &Path) -> Option<PathBuf> {
    let mut best = None;
    walk_bits(dir, &mut best);
    best.map(|(_, p)| p)
}

fn walk_bits(dir: &Path, best: &mut Option<(std::time::SystemTime, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk_bits(&p, best);
        } else if p.extension().is_some_and(|x| x == "bit")
            && !p.to_string_lossy().contains(".idcode-")
            && let Ok(t) = e.metadata().and_then(|m| m.modified())
            && best.as_ref().is_none_or(|(bt, _)| t > *bt)
        {
            *best = Some((t, p));
        }
    }
}

/// The newest `.bit` under the project's `out/` (exported deliverables), else `build/`.
pub fn newest_bitstream(project: &Path) -> Option<PathBuf> {
    ["out", "build"].iter().find_map(|sub| newest_bitstream_under(&project.join(sub)))
}

fn on_path(bin: &str) -> bool {
    Command::new(bin)
        .arg("--help")
        .output()
        .is_ok()
}

/// Whether a USB device `vid:pid` is present under `sysfs` (`/sys/bus/usb/devices`).
pub fn usb_device_present(sysfs: &Path, vid: &str, pid: &str) -> bool {
    let read = |p: PathBuf| fs::read_to_string(p).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    fs::read_dir(sysfs).into_iter().flatten().flatten().any(|e| {
        read(e.path().join("idVendor")) == vid && read(e.path().join("idProduct")) == pid
    })
}

/// `C:\Users\x\shortshift.exe` -> `/mnt/c/Users/x/shortshift.exe` (WSL's default mount
/// root); None for anything that is not an absolute drive path.
pub fn windows_to_wsl_path(p: &str) -> Option<PathBuf> {
    let b = p.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !(b[2] == b'\\' || b[2] == b'/') {
        return None;
    }
    Some(PathBuf::from(format!("/mnt/{}/{}", (b[0] as char).to_ascii_lowercase(), p[3..].replace('\\', "/"))))
}

/// The Windows shortshift.exe that set up this WSL system, from `record` (setup writes it).
pub fn windows_exe(record: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(record).ok()?;
    let win = text.trim();
    // wslpath knows the configured mount root; /mnt is the default
    let via_wslpath = Command::new("wslpath")
        .args(["-u", win])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    via_wslpath.or_else(|| windows_to_wsl_path(win)).filter(|p| p.is_file())
}

/// What flash does about the board's USB before running openFPGALoader.
#[derive(Debug, PartialEq, Eq)]
pub enum Attach {
    /// Not the shortshift WSL system, or the programmer is already visible.
    Nothing,
    /// Run this Windows exe's `attach-board`.
    Through(PathBuf),
}

/// Pure over its inputs: in WSL, with a recorded exe and no programmer visible, attach.
pub fn attach_plan(platform: &str, programmer_visible: bool, exe: Option<PathBuf>) -> Attach {
    match (platform, programmer_visible, exe) {
        ("wsl", false, Some(exe)) => Attach::Through(exe),
        _ => Attach::Nothing,
    }
}

/// The bitstream a Windows programmer (Digilent Adept, Vivado Hardware Manager) should
/// load when the board cannot reach Linux: the stream as flash would send it (a same-die
/// patched copy is written beside the original, `<name>.idcode-<board>.bit`), by its
/// Windows path.
fn for_windows_tools(bit: &Path, adapted: Option<&[u8]>, target: &Target) -> String {
    let file = match (adapted, target) {
        (Some(bytes), Target::Board(b)) => {
            let stem = bit.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let copy = bit.with_file_name(format!("{stem}.idcode-{b}.bit"));
            if fs::write(&copy, bytes).is_ok() { copy } else { bit.to_path_buf() }
        }
        _ => bit.to_path_buf(),
    };
    Command::new("wslpath")
        .arg("-w")
        .arg(&file)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| file.display().to_string())
}

/// In the shortshift WSL system: have Windows attach the board (usbipd-win) when it is not
/// here yet. A Basys3 that cannot be attached stops the flash with the exe's reason and the
/// bitstream to load from Windows instead; for other targets (another cable, attached by
/// hand) openFPGALoader still gets its try.
fn attach_from_windows(target: &Target, bit: &Path, adapted: Option<&[u8]>) -> Result<(), String> {
    let platform = crate::doctor::platform();
    if platform != "wsl" {
        return Ok(());
    }
    let visible = usb_device_present(Path::new("/sys/bus/usb/devices"), PROGRAMMER_VID, PROGRAMMER_PID);
    let Attach::Through(exe) = attach_plan(platform, visible, windows_exe(Path::new(WINDOWS_EXE_RECORD))) else {
        return Ok(());
    };
    println!("[flash] attaching the board to this Linux system through Windows (usbipd-win)");
    let ok = Command::new(&exe).arg("attach-board").status().is_ok_and(|s| s.success());
    let known_board = matches!(target, Target::Board(b) if table().boards.contains_key(b));
    match (ok, known_board) {
        (true, _) => Ok(()),
        (false, true) => Err(format!(
            "the board is not attached to the shortshift Linux system (the reason is above).\n\
             To program it from Windows instead, open this bitstream in Digilent Adept or \
             Vivado Hardware Manager:\n  {}",
            for_windows_tools(bit, adapted, target)
        )),
        (false, false) => {
            println!("[flash] Windows could not attach the board to Linux; trying openFPGALoader, the board programmer, anyway");
            Ok(())
        }
    }
}

/// An installed toolchain image that carries openFPGALoader (all of them, via the base).
fn programmer_image(home: &ShortshiftHome) -> Option<String> {
    [Toolchains::Openxc7, Toolchains::Opensstore]
        .into_iter()
        .find_map(|t| crate::images::installed(home, t).ok().flatten())
        .map(|i| i.image_id)
}

/// Which openFPGALoader flash runs first.
#[derive(Debug, PartialEq, Eq)]
pub enum Programmer {
    /// The host's (on Linux, the image's is the fallback when it fails).
    Host,
    /// The one in a toolchain image, with the USB bus passed through (Linux only).
    Image,
    None,
}

/// Pure: the host's openFPGALoader when there is one, else the image's on Linux.
pub fn next_programmer(host_on_path: bool, image_installed: bool, linux: bool) -> Programmer {
    match (host_on_path, image_installed && linux) {
        (true, _) => Programmer::Host,
        (false, true) => Programmer::Image,
        (false, false) => Programmer::None,
    }
}

/// Where to load the stream: an openFPGALoader board, or a JTAG cable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Board(String),
    Cable(String),
}

impl Target {
    fn args(&self) -> [&str; 2] {
        match self {
            Target::Board(b) => ["-b", b],
            Target::Cable(c) => ["-c", c],
        }
    }
    fn label(&self) -> String {
        match self {
            Target::Board(b) => b.clone(),
            Target::Cable(c) => format!("cable {c}"),
        }
    }
}

/// The target when none is given: a table board whose die the stream is for (or adapts
/// to). Anything else must be named.
pub fn infer_target(bits: &[u8]) -> Result<Target, String> {
    let t = table();
    if let Some(id) = read_idcode(bits) {
        for (name, b) in &t.boards {
            let adapts = t
                .equivalences
                .iter()
                .any(|e| e.from_idcode == id && e.to_idcode == b.die_idcode);
            if b.die_idcode == id || adapts {
                return Ok(Target::Board(name.clone()));
            }
        }
    }
    Err("name the target: --board <openFPGALoader board> or --cable <JTAG cable> \
         (`openFPGALoader --list-boards` / `--list-cables`)"
        .into())
}

pub fn flash(
    home: &ShortshiftHome,
    project: &Path,
    bit: Option<&Path>,
    toolchain: Option<&str>,
    target: Option<Target>,
    extra: &[String],
) -> Result<(), String> {
    let bit = match (bit, toolchain) {
        (Some(b), _) => project.join(b),
        (None, Some(tc)) => newest_bitstream_of(project, tc).ok_or_else(|| {
            format!("no {tc} bitstream under {}/build; run `shortshift build --toolchain {tc}` first", project.display())
        })?,
        (None, None) => newest_bitstream(project).ok_or_else(|| {
            format!(
                "No bitstream found under `{}/out` or `build`. Run `shortshift build` first.",
                project.display()
            )
        })?,
    };
    let bits = fs::read(&bit).map_err(|e| format!("cannot read {}: {e}", bit.display()))?;
    let target = match target {
        Some(t) => t,
        None => infer_target(&bits)?,
    };
    let adapted = match &target {
        Target::Board(b) => adapt(&bits, b)?,
        Target::Cable(_) => None,
    };
    let tmp = std::env::temp_dir().join(format!("shortshift-flash-{}", std::process::id()));
    fs::create_dir_all(&tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
    let flash_path = tmp.join("flash.bit");
    fs::write(&flash_path, adapted.as_deref().unwrap_or(&bits))
        .map_err(|e| format!("cannot write {}: {e}", flash_path.display()))?;
    println!("[flash] {} -> {}", bit.display(), target.label());
    if let Err(e) = attach_from_windows(&target, &bit, adapted.as_deref()) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let host = || {
        Command::new("openFPGALoader")
            .args(target.args())
            .args(extra)
            .arg(&flash_path)
            .status()
    };
    let in_image = |image: &str| {
        Command::new("docker")
            .args(["run", "--rm", "--privileged", "-v", "/dev/bus/usb:/dev/bus/usb", "-v"])
            .arg(format!("{}:/flash", tmp.display()))
            .args(["--entrypoint", "openFPGALoader", image])
            .args(target.args())
            .args(extra)
            .arg("/flash/flash.bit")
            .status()
    };
    // Docker reaches USB only on Linux (WSL included)
    let image = if cfg!(target_os = "linux") { programmer_image(home) } else { None };
    let status = match next_programmer(on_path("openFPGALoader"), image.is_some(), cfg!(target_os = "linux")) {
        Programmer::Host => {
            let first = host();
            // a distro openFPGALoader without the board's udev rule cannot open it; the
            // image's runs privileged and can
            match (&first, &image) {
                (Ok(st), Some(img)) if !st.success() => {
                    println!("[flash] this computer's openFPGALoader failed; trying the copy in the toolchain image");
                    in_image(img)
                }
                _ => first,
            }
        }
        Programmer::Image => in_image(image.as_deref().unwrap_or_default()),
        Programmer::None => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(if cfg!(target_os = "linux") {
                "no openFPGALoader on PATH and no toolchain image installed to run it from; \
                 run `shortshift install openxc7`, or install openFPGALoader (your distro's package)"
                    .into()
            } else {
                "flashing needs openFPGALoader on this host (Docker here cannot reach USB): \
                 `brew install openfpgaloader` on macOS"
                    .into()
            });
        }
    };
    let _ = fs::remove_dir_all(&tmp);
    let status = status.map_err(|e| format!("cannot run openFPGALoader: {e}"))?;
    if !status.success() {
        let wsl = if crate::doctor::platform() == "wsl" {
            " (WSL: in PowerShell, `usbipd list` should show the board as Attached)"
        } else {
            ""
        };
        return Err(format!(
            "openFPGALoader failed ({status}): is the board plugged in by USB and switched on?{wsl}"
        ));
    }
    println!("[flash] done");
    Ok(())
}

#[cfg(test)]
#[path = "tests/flash_tests.rs"]
mod tests;
