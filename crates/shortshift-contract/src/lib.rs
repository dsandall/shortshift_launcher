//! shortshift-contract: what the launcher and a toolchain exchange, with no toolchain's
//! own vocabulary in it.
//!
//! * [`execution`]: the execution config (`runtime.toml`). The launcher writes it; the
//!   toolchain reads it. Tools and data paths are keyed by the toolchain's own names.
//! * [`adapter`]: the adapter protocol. The toolchain describes its options and attests
//!   each build; the launcher hashes and stores what it gets back.
//!
//! A toolchain's own typed contract (opensstore's `opensstore-contract`) depends on this
//! crate. The launcher never links a toolchain's crate.

pub mod adapter;
pub mod execution;

#[cfg(test)]
#[path = "tests/lib_tests.rs"]
mod tests;
