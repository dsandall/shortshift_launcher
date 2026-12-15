//! vault — the shortshift-level verification store.
//!
//! Maps a single HDL configuration to its builds under different toolchains (and, for
//! opensstore, different toolchain options), then links each placed-and-routed artifact to
//! its Vivado-oracle reading — all content-addressed and cached per example for later
//! analysis. Three levels, on disk per example:
//!
//!   examples/<design>/.vault/<logical_design_id>/
//!       design.json                    the manifest behind the id
//!       builds/<build_id>/
//!           build.json                 toolchain identity + canonical options + artifact
//!           runtime/                   append-only measurements, stamped with the
//!                                      machine's hw/sw listing (a stamp, never identity)
//!           oracle/                    fmax readings keyed {artifact sha, bridge-jar sha,
//!                                      vivado version, period} — one build, many periods
//!
//! IDENTITIES. `logical_design_id` = sv-elab structural fingerprint of the HDL (the shared
//! `svelab` crate — slang via the SVELAB image) + raw-sha data leaves (fw *.bin) + top +
//! part, with the hasher tag in key material. `toolchain_runtime_config_id` is deliberate
//! naming: for opensstore, `runtime.toml` IS the contract — hashed with paths RESOLVED TO
//! CONTENT (backend, image id, binary sha256, chipdb sha), never the raw file, so the host
//! can't smuggle into an identity. `build_id` = hash{design, toolchain config, options}.
//!
//! DOCTRINE: hard errors over ambiguity, provenance first, fewest paths.
//! Fingerprinting is sv-elab or HARD ERROR, with no fallback tier. Unplanned options
//! error naming the offender: an option silently dropped from key material maps two
//! different builds to one identity.
//!
//! STATED GIVENS:
//!   * cold-bind = gens-only + bind-only. cold-bind is therefore NOT DATA: stored records
//!     are monolithic | gens-only | bind-only, and cold-bind may only surface at the very
//!     end, in the human display path, as a derived sum. The subtraction property does NOT
//!     apply — never calculate a gen or bind time from cold-bind minus the other.
//!   * opensstore monolithic ≈ openxc7 runtime.
//!
//! The launcher never links the sstore engine; it links the shared `svelab` crate
//! (`crates/svelab`), which wraps the docker slang path. Going native later is a swap
//! inside that crate plus a new hasher tag.

pub mod adapter;
pub mod auto;
pub mod collect;
pub mod export;
pub(crate) mod machine;
pub mod model;
pub mod pin;
pub mod store;
