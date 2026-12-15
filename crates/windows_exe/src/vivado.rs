//! Windows-host detection only. Never forwarded into WSL; no shim exists yet.
//! AMD support article 000037996 documents the 2025.1 layout reversal:
//! https://adaptivesupport.amd.com/s/article/000037996
//! Search both C:\AMD and C:\Xilinx with both legacy and 2025.1+ layouts.
use crate::vivado_discovery::{Detected, Host, Search};
use std::path::PathBuf;
use std::sync::OnceLock;

static STARTUP: OnceLock<Option<Detected>> = OnceLock::new();

/// Available to the future read-only GUI checkbox. Initialized before opening setup's
/// window (and at console setup startup), so no discovery happens on GUI repaint.
pub fn startup_detection() -> &'static Option<Detected> {
    STARTUP.get_or_init(|| {
        Search {
            host: Host::Windows,
            override_path: None,
            path_dirs: vec![],
            roots: vec![PathBuf::from(r"C:\AMD"), PathBuf::from(r"C:\Xilinx")],
        }
        .discover()
        .into_iter()
        .next()
    })
}
