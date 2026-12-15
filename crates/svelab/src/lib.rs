//! svelab — sv-elab semantic HDL fingerprinting as a shared crate.
//!
//! ONE fingerprint language for every consumer: elaborate the design with slang (the
//! `read_slang` frontend built into the SVELAB image's yosys), strip the volatile fields
//! from the `write_json` netlist, and canonical-hash what remains — the hash reflects
//! STRUCTURE only, so comment/formatting edits fingerprint identically while any logic
//! change re-keys.
//!
//! DOCTRINE: no fallback tier and no second path. sv-elab succeeds or this crate
//! returns a hard error naming exactly what was missing — a fingerprint produced any other
//! way is a provenance lie waiting to be cached. Callers therefore record the hasher tag
//! (`HASHER`) beside every id they store, so a future tier (e.g. native slang bindings)
//! can never silently collide with this one.
//!
//! The crate reads NO environment: `SvelabEnv` is explicit, and resolving the image
//! is the caller's business. One entry point: [`svelab_netlist_hash`].

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The hasher tag consumers must record beside ids produced by this crate.
pub const HASHER: &str = "sv-elab";

/// The image the elaboration runs in. In container-keyed stores the image id is KEY
/// MATERIAL — callers pin it explicitly in `SvelabEnv`; this const is the repo's one
/// canonical spelling of the default.
pub const SVELAB_IMAGE: &str = "opensstore:debian-trixie-yosys069";

/// read_slang flags — part of what defines the fingerprint (a flag change changes
/// elaboration, hence the hash). Kept identical to sstore's spec.rs.
pub const READ_SLANG_FLAGS: &[&str] = &["--timescale", "1ns/1ns", "--relax-enum-conversions"];

/// The HDL extensions the fingerprint closure recognizes.
pub const HDL_EXTS: &[&str] = &[".v", ".sv", ".vh", ".svh", ".svi", ".vs"];

/// Xilinx primitive stubs for WHOLE-DESIGN elaboration (`SvelabEnv::with_xilinx_stubs`).
/// The sv-elab fork removed `--ignore-unknown-modules` on purpose (No-unknown-modules
/// policy): every module must be defined, so primitives get explicit stubs — grown here
/// DELIBERATELY, one per hard "unknown module" error, never auto-blackboxed. The stub
/// text is fingerprint-definition material: consumers fold `sha256 of this const` into
/// their key material when stubs are on. (BUFG body mirrors the repo's verilog-lint stub.)
pub const XILINX_STUBS: &str = "`default_nettype none
module BUFG (input wire I, output wire O);
    assign O = I;
endmodule
`default_nettype wire
";

pub fn is_hdl_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    HDL_EXTS.iter().any(|e| lower.ends_with(e))
}

// ── hashing primitives (the canonical language every consumer shares) ──────────────────────

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Canonical hash of a JSON value: compact serialization over sorted keys (serde_json's
/// default BTreeMap Map — see the Cargo.toml warning against `preserve_order`).
pub fn canonical_hash(v: &Value) -> String {
    sha256_bytes(
        serde_json::to_string(v)
            .expect("Value serializes")
            .as_bytes(),
    )
}

// ── netlist canonicalization ───────────────────────────────────────────────────────────────

/// Strip volatile fields from a yosys `write_json` netlist so the hash captures STRUCTURE
/// only: drop the top-level `creator` (tool-identity string) and recursively remove every
/// `src` attribute (source locations — file/line, which move under formatting edits).
pub fn strip_netlist(v: &mut Value) {
    if let Value::Object(map) = v {
        map.remove("src");
        for (_k, child) in map.iter_mut() {
            strip_netlist(child);
        }
    } else if let Value::Array(arr) = v {
        for child in arr.iter_mut() {
            strip_netlist(child);
        }
    }
}

// ── the elaboration run ────────────────────────────────────────────────────────────────────

/// The execution contract, EXPLICIT — this crate reads no environment (module docs).
pub struct SvelabEnv {
    /// the image the elaboration runs in (typically [`SVELAB_IMAGE`]).
    pub image: String,
    /// the repo checkout mounted at `/repo` — source paths resolve under it.
    pub repo_root: PathBuf,
    /// Elaborate with [`XILINX_STUBS`] prepended (whole-design tops instantiate
    /// primitives; partition wrappers never do). OFF for sstore's per-partition hashing —
    /// turning it on there would silently rotate every spec address, and a rotation must
    /// be a deliberate SCHEMA bump, not a side effect.
    pub with_xilinx_stubs: bool,
    /// The caller already runs inside `image`: exec yosys directly in `cwd` instead of
    /// `docker run`. Same command, same netlist; `image` still names the toolchain.
    pub in_image: bool,
}

/// The yosys lowering command (public so other consumers key/log the same spelling).
pub fn lower_cmd(srcs: &str, top: &str, flags: &str) -> String {
    format!(
        "yosys -q -l /out/y.log -p 'read_slang {srcs} --top {top} {flags}; write_json /out/ast.json'"
    )
}

/// THE entry point: elaborate `sources` (paths relative to `cwd`, which must sit under
/// `env.repo_root`) with top `top`, and return the canonical structural netlist hash.
/// Every failure is a hard error naming what was missing — no fallback (module docs).
/// Judges the run by EXIT STATUS and reads diagnostics from the `-l` log: piped stdout
/// silently drops slang diagnostics on error.
pub fn svelab_netlist_hash(
    env: &SvelabEnv,
    cwd: &Path,
    top: &str,
    sources: &[String],
) -> Result<String, String> {
    Ok(svelab_canonical_netlist(env, cwd, top, sources)?.0)
}

/// Like [`svelab_netlist_hash`] but ALSO returns the canonical netlist bytes themselves
/// (the exact compact-sorted serialization the hash is computed over — so
/// `sha256(bytes) == hash` by construction). A caller can persist these bytes and feed
/// them straight to `read_json`: the keyed identity IS the build input.
pub fn svelab_canonical_netlist(
    env: &SvelabEnv,
    cwd: &Path,
    top: &str,
    sources: &[String],
) -> Result<(String, String), String> {
    svelab_canonical_netlist_with(env, cwd, top, sources, &[])
}

/// Top-level parameter overrides for an elaboration, from a plan's `params` object.
/// Values are integers or plain tokens (`[A-Za-z0-9_.+-]+`); they reach a shell-quoted
/// yosys script, so anything else is rejected rather than escaped.
pub fn params_from_json(v: Option<&Value>) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(v) = v else { return Ok(out) };
    let obj = v.as_object().ok_or("params must be an object")?;
    let ident = |s: &str| {
        let mut c = s.chars();
        c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
            && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    for (k, val) in obj {
        if !ident(k) {
            return Err(format!("param name {k:?} is not an identifier"));
        }
        let text = match val {
            Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
            Value::String(t)
                if !t.is_empty()
                    && t.chars().all(|ch| ch.is_ascii_alphanumeric() || "_.+-".contains(ch)) =>
            {
                t.clone()
            }
            _ => return Err(format!("param {k}: value must be an integer or a plain token")),
        };
        out.insert(k.clone(), text);
    }
    Ok(out)
}

/// `-G NAME=VALUE` read_slang flags for `params`, in sorted name order.
pub fn param_flags(params: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    params
        .iter()
        .flat_map(|(k, v)| ["-G".to_string(), format!("{k}={v}")])
        .collect()
}

/// [`svelab_canonical_netlist`] with extra read_slang flags (e.g. [`param_flags`]).
/// Empty `extra_flags` runs the exact command the plain entry point runs.
pub fn svelab_canonical_netlist_with(
    env: &SvelabEnv,
    cwd: &Path,
    top: &str,
    sources: &[String],
    extra_flags: &[String],
) -> Result<(String, String), String> {
    if sources.is_empty() {
        return Err(format!("sv-elab given no sources for top {top}"));
    }
    // workdir inside the container = cwd under the /repo mount, so relative source paths
    // resolve exactly as on the host.
    let rel = cwd.strip_prefix(&env.repo_root).map_err(|_| {
        format!(
            "cwd {} is not under repo root {}",
            cwd.display(),
            env.repo_root.display()
        )
    })?;
    let workdir = format!("/repo/{}", rel.to_string_lossy());

    let out_dir = std::env::temp_dir().join(format!("svelab-{}-{top}", std::process::id()));
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let cleanup = |msg: String| {
        let _ = std::fs::remove_dir_all(&out_dir);
        msg
    };

    let mut srcs: Vec<String> = Vec::new();
    if env.with_xilinx_stubs {
        // the stub rides the /out mount so no repo file is touched; prepended so the
        // definitions exist before any use (order is deterministic either way).
        std::fs::write(out_dir.join("xilinx_stubs.v"), XILINX_STUBS)
            .map_err(|e| cleanup(format!("cannot write xilinx stubs: {e}")))?;
        srcs.push("/out/xilinx_stubs.v".to_string());
    }
    srcs.extend(sources.iter().cloned());
    let flags: Vec<String> = READ_SLANG_FLAGS
        .iter()
        .map(|f| f.to_string())
        .chain(extra_flags.iter().cloned())
        .collect();
    let yosys_cmd = lower_cmd(&srcs.join(" "), top, &flags.join(" "));
    let cmd = if env.in_image {
        let mut c = Command::new("/bin/sh");
        c.arg("-c")
            .arg(yosys_cmd.replace("/out/", &format!("{}/", out_dir.display())))
            .current_dir(cwd);
        c
    } else {
        let mut c = Command::new("docker");
        c.args(["run", "--rm", "--entrypoint", "/bin/sh"]);
        // containers write /out as us — root-owned residue blocks later host-side deletion.
        if let Some(ug) = host_uid_gid() {
            c.args(["-u", &ug]);
        }
        c.args(["-e", "HOME=/tmp"]);
        for m in [
            format!("{}:/repo", env.repo_root.display()),
            format!("{}:/out", out_dir.display()),
        ] {
            c.args(["-v".to_string(), m]);
        }
        c.args(["-w", &workdir, &env.image, "-c", &yosys_cmd]);
        c
    };
    let mut cmd = cmd;
    let what = if env.in_image { "yosys" } else { "docker" };
    let run = cmd
        .output()
        .map_err(|e| cleanup(format!("failed to spawn {what}: {e}")))?;
    let ast = out_dir.join("ast.json");
    if !run.status.success() || !ast.is_file() {
        // real diagnostics live in the log, not the dropped stdout.
        let log = std::fs::read_to_string(out_dir.join("y.log")).unwrap_or_default();
        let tail: Vec<&str> = {
            let mut t: Vec<&str> = log.lines().rev().take(4).collect();
            t.reverse();
            t
        };
        return Err(cleanup(format!(
            "sv-elab lowering failed (top={top}, rc={:?}): {}",
            run.status.code(),
            tail.join(" | ")
        )));
    }
    let text = std::fs::read(&ast).map_err(|e| cleanup(format!("cannot read netlist: {e}")))?;
    let _ = std::fs::remove_dir_all(&out_dir);
    let mut v: Value =
        serde_json::from_slice(&text).map_err(|e| format!("netlist not valid json: {e}"))?;
    // drop the top-level tool-identity string, then strip every source-location `src`:
    // the hash then reflects structure only.
    if let Value::Object(map) = &mut v {
        map.remove("creator");
    }
    strip_netlist(&mut v);
    let bytes = serde_json::to_string(&v).expect("Value serializes");
    Ok((sha256_bytes(bytes.as_bytes()), bytes))
}

/// Host uid:gid for the container. Best-effort: `None` omits `-u` (the out dir is a
/// throwaway temp dir, so worst case is root-owned residue in /tmp).
fn host_uid_gid() -> Option<String> {
    let uid = Command::new("id").arg("-u").output().ok()?;
    let gid = Command::new("id").arg("-g").output().ok()?;
    if uid.status.success() && gid.status.success() {
        Some(format!(
            "{}:{}",
            String::from_utf8_lossy(&uid.stdout).trim(),
            String::from_utf8_lossy(&gid.stdout).trim()
        ))
    } else {
        None
    }
}

#[cfg(test)]
#[path = "tests/lib_tests.rs"]
mod tests;
