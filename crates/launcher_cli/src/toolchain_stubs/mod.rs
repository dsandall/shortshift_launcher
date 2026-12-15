//! Per-toolchain stubs: one module per installable toolchain, each owning that
//! toolchain's install (submodule init + in-repo build, or the bundle download). The
//! manager dispatches to these by channel; one module per channel, named for it.

pub mod opensstore;
pub mod openxc7;
pub mod vivado;

/// The opensstore option surface, from the engine's own `sstore vault describe`
/// (`options-schema`), plus the knobs the LAUNCHER owns. Kept in a separate
/// `launcher_knobs` key rather than folded into `knobs`: those are engine `SPLIT_*` envs
/// that enter the knobs-key projection, and a launcher-side CLI knob has neither an env
/// nor a place in that key.
pub fn opensstore_options_schema(
    home: &crate::ShortshiftHome,
) -> Result<serde_json::Value, String> {
    let mut schema = serde_json::to_value(crate::vault::adapter::describe(home)?)
        .expect("describe serializes");
    if let Some(map) = schema.as_object_mut() {
        map.insert(
            "launcher_knobs".into(),
            serde_json::json!([crate::store_cache::describe()]),
        );
        // vault collect accepts custom-point knobs (GUI refusal contract: presence of
        // this key = the oracle path takes knobs; eligibility rides `custom_knobs`).
        map.insert(
            "collect".into(),
            serde_json::json!({
                "knobs": {
                    "flag": "--knob",
                    "spelling": "name=value",
                    "requires": "--only <bind style>",
                },
                // vault collect has the mono-fp point (GUI refusal contract: presence
                // of this key = the oracle path takes mono-fp; named-only, never the
                // stock sweep).
                "mono_fp": {
                    "only": "mono-fp",
                    "requires": "--fp-scope union|per-gen; confine_rest defaults interspersed",
                }
            }),
        );
    }
    Ok(schema)
}

use clap::ValueEnum;
use serde::Deserialize;
use std::fs;
use std::path::Path;

/// The toolchains shortshift knows how to install. `opensstore` is the source toolchain the
/// repo carries at `modules/opensstore`.
// `ValueEnum` is the SINGLE authority for the toolchain names: the `#[value(name)]` strings
// are the only string literals of a toolchain in the codebase. Everything else defers to it —
// `FromStr` parses through it, `Deserialize` parses through `FromStr`, and `Display` reads
// clap's own value name back out. That last one matters: because `Display` prints the exact
// string clap parses, `t.to_string().parse()` round-trips by construction — a name and its
// spelling cannot drift apart.
#[derive(Debug, Clone, Copy, ValueEnum, Eq, PartialEq)]
pub enum Toolchains {
    #[value(name = "opensstore")]
    Opensstore,
    #[value(name = "vivado")]
    Vivado,
    #[value(name = "openxc7")]
    Openxc7,
}

impl std::str::FromStr for Toolchains {
    type Err = String;

    /// The one boundary parse: a CLI arg, a `default` file, or a `toolchain.toml` name
    /// becoming the enum. clap already knows the value names, so it does the work.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        <Toolchains as ValueEnum>::from_str(s, false)
    }
}

impl std::fmt::Display for Toolchains {
    /// The one render: enum -> canonical string, read from clap's OWN value name so it is
    /// always the string `from_str` accepts. `to_string()` (via the `ToString` blanket impl)
    /// is what path-building and the `default` file use.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            self.to_possible_value()
                .expect("every Toolchains variant has a value name")
                .get_name(),
        )
    }
}

impl<'de> Deserialize<'de> for Toolchains {
    /// The TOML boundary defers to `FromStr`, so serde carries no copy of the names. An
    /// unknown `name = "..."` fails with clap's "possible values" list, not serde's terse
    /// "unknown variant".
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// The interface contract shortshift knows about a toolchain.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Toolchain {
    pub name: Toolchains, // what it's called
    pub version: String,  // unimplemented
    /// Present on a source/dev toolchain: how to build it after a clone.
    #[serde(default)]
    pub source: Option<Source>,

    // ── PARSED AND REFUSED (see `load`) ──────────────────────────────────────────────
    // Nothing honors these, so they are declared ONLY so a manifest that sets them fails
    // loudly instead of being silently ignored (a stale key outliving what it configured).
    //   [entry] build — a script the launcher would exec to drive a design build.
    //   flavor — source-vs-binary channel; no binary channel exists.
    #[serde(default)]
    pub entry: Option<Entry>,
    #[serde(default)]
    pub flavor: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// Path (relative to the toolchain dir) of the build driver shortshift would exec.
    pub build: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Source {
    /// Path (relative to the clone) of the repo's OWN build script. shortshift runs it
    /// after the clone with cwd = the clone; the script is a repo artifact, never part
    /// of shortshift (that's what keeps the manager "clone-a-repo-run-a-script" minimal).
    pub build: String,
}

impl Toolchain {
    pub fn load(dir: &Path) -> Result<Toolchain, String> {
        let path = dir.join("toolchain.toml");
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let tc: Toolchain =
            toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
        // Refuse the un-wired keys rather than accept a manifest we would not obey.
        if tc.entry.is_some() {
            return Err(format!(
                "{}: [entry] build is not wired up — the launcher drives builds itself \
                 (make, or opensstore_driver for opensstore). Remove the key, or wire the \
                 exec back in before declaring it.",
                path.display()
            ));
        }
        if tc.flavor.is_some() {
            return Err(format!(
                "{}: `flavor` is not wired up — nothing branches on it. Remove the key, or \
                 wire the source/binary distinction back in before declaring it.",
                path.display()
            ));
        }
        Ok(tc)
    }
}
