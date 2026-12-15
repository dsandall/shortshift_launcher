//! The adapter protocol: how a toolchain tells the launcher what it can build and what a
//! build was.
//!
//! A toolchain ships a host command that answers two calls with JSON on stdout
//! (opensstore: `sstore vault describe` and `sstore vault point`):
//!
//! * `describe` returns a [`Describe`]: its knobs, its collectable points and any extra
//!   option surface a GUI renders.
//! * `point` returns a [`PointRecord`] for one build: the runtime identity, the canonical
//!   option point, the environment the build must see, row fields and the oracle input.
//!   Without `--attest` it is a prediction from inputs and environment (skip probes,
//!   failed runs); with `--attest` the toolchain reads the build's own outputs and refuses
//!   a point they contradict.
//!
//! The launcher owns the hashing (`build_id`, `toolchain_runtime_config_id`) and storage.
//! A runtime config hashes as `{"toolchain": name} ∪ runtime_config`, so a toolchain that
//! keeps its field names keeps its build ids.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Protocol version both calls carry. A launcher refuses a schema it does not know.
pub const SCHEMA: u32 = 1;

/// Whether a knob is part of build identity.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Keyed {
    /// Enters the option point (output-affecting).
    Keyed,
    /// Deliberately outside identity (read-only hooks, cache policy).
    Unkeyed,
    /// Recorded as provenance, never identity.
    Recorded,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KnobKind {
    Flag { default_on: bool },
    /// `default: None` means the knob is absent when unset.
    Value { default: Option<String> },
    Enum { values: Vec<String>, default: String },
}

/// One toolchain knob, carried by an environment variable.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Knob {
    pub name: String,
    pub env: String,
    /// The toolchain's own grouping (opensstore: `bind` or `gen`).
    pub scope: String,
    pub keyed: Keyed,
    pub kind: KnobKind,
    pub doc: String,
}

/// A point `vault collect` can build.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PointDef {
    /// The `--only` label.
    pub label: String,
    /// The `shortshift build --flow` it runs.
    pub flow: String,
    /// In the default sweep; otherwise collected only when named.
    pub stock: bool,
    /// Collect inputs the point needs (`fp_scope`, `floorplan`).
    #[serde(default)]
    pub requires: Vec<String>,
    /// Takes `--knob` deviations.
    #[serde(default)]
    pub takes_knobs: bool,
    /// A failed build fails the collect (after the other points' oracle readings).
    /// Otherwise a failure is recorded as data and the sweep goes on.
    #[serde(default)]
    pub fatal: bool,
    /// The child build's own record is the point's record: collect checks that it
    /// landed on the predicted build and appends no row of its own.
    #[serde(default)]
    pub child_records: bool,
}

/// `vault describe`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Describe {
    pub schema: u32,
    pub toolchain: String,
    pub knobs: Vec<Knob>,
    /// In collection order.
    pub points: Vec<PointDef>,
    /// The toolchain's remaining option surface (modes, presets, deprecations), passed
    /// through to GUIs untouched.
    #[serde(flatten)]
    pub surface: Map<String, Value>,
}

impl Describe {
    pub fn knob(&self, name: &str) -> Option<&Knob> {
        self.knobs.iter().find(|k| k.name == name)
    }
    pub fn point(&self, label: &str) -> Option<&PointDef> {
        self.points.iter().find(|p| p.label == label)
    }
}

/// What the oracle measures for a point.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OracleSpec {
    /// Project-relative directory holding the artifact.
    pub dir: String,
    pub fasm: String,
    pub top: String,
    /// Prefix for the oracle's scratch files.
    pub prefix: String,
}

/// `vault point`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PointRecord {
    pub schema: u32,
    pub toolchain: String,
    /// Identity fields, hashed with the toolchain name.
    pub runtime_config: Map<String, Value>,
    /// The canonical option point.
    pub options: Value,
    /// Environment the build must see to land on this point.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Fields for the runtime row.
    #[serde(default)]
    pub extra: Map<String, Value>,
    /// Present when the toolchain produced something the oracle can time.
    #[serde(default)]
    pub oracle: Option<OracleSpec>,
    /// The toolchain's content key for the build's artifact package, for pinning.
    #[serde(default)]
    pub artifact_key: Option<String>,
    /// When the file carrying `artifact_key` was written (epoch ms). The launcher pins
    /// only a key written by the run it is recording.
    #[serde(default)]
    pub artifact_mtime_ms: Option<u64>,
    /// Project-relative files to keep beside the row as evidence (usage reports).
    #[serde(default)]
    pub evidence: Vec<String>,
}

impl PointRecord {
    /// The runtime config as the launcher hashes it.
    pub fn canonical_runtime_config(&self) -> Value {
        let mut m = self.runtime_config.clone();
        m.insert("toolchain".into(), Value::String(self.toolchain.clone()));
        Value::Object(m)
    }
}
