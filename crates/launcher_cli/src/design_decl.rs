//! design_decl — the `[design]` block of a project's `shortshift.toml`: the ONE design
//! declaration every consumer reads. Examples declare WHAT the design is; toolchains and
//! the vault decide HOW to build/measure it.
//!
//!   [design]
//!   top = "bram_gen_test_top"
//!   sources = ["bram_gen_test_top.v", "genA.v", "genB.v"]   # HDL closure roots
//!   xdc = "basys3.xdc"                # optional constraints (a data leaf to the vault)
//!   part = "xc7a50tcpg236-1"          # optional; defaults to the repo-wide 50t
//!   plan = "split_flow.json"          # optional; split-flow designs only
//!   prepare = "gen_farm.py"           # optional; the generator hook (owns its stamping,
//!                                     # writes build/prepared.toml with resolved outputs)
//!   [sim]                             # optional; `shortshift sim`
//!   top = "tb_top"                    # the testbench module
//!   sources = ["tb_top.v"]            # testbench files ([design] sources are added)
//!   tool = "iverilog"                 # or "verilator"; default iverilog
//!   flags = ["-DFAST"]                # extra compiler flags
//!   [params]                          # optional; declared knobs for `prepare`
//!   core = { default = "otter", choices = ["otter", "hazard3"] }
//!   n = { default = "4" }
//!
//! STRICT: unknown keys are hard errors (serde deny_unknown_fields) — a typo'd key that
//! silently vanishes is how two different declarations alias one design. Param values and
//! defaults are STRINGS (key-material discipline: no floats, no reformatting forks).
//! Toolchain-specific knobs (e.g. a yosys flag) are NOT design params — they belong to
//! toolchain option material, never here.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Bits are compiled for the 50t everywhere.
pub const DEFAULT_PART: &str = "xc7a50tcpg236-1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    design: Option<Design>,
    params: Option<BTreeMap<String, Param>>,
    yosys: Option<Yosys>,
    sim: Option<SimDecl>,
    // Old blocks, tolerated (warned, not consumed) so existing files keep parsing:
    toolchain: Option<toml::Value>,
    build: Option<toml::Value>,
    profile: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Design {
    top: String,
    #[serde(default)]
    sources: Vec<String>,
    /// non-HDL design inputs (firmware .mem/.bin — vault data leaves).
    #[serde(default)]
    data: Vec<String>,
    xdc: Option<String>,
    part: Option<String>,
    plan: Option<String>,
    prepare: Option<String>,
}

/// `[yosys] flags`: extra `synth_xilinx` flags (e.g. `-nodsp`) for every flow that runs
/// yosys. Toolchain option material, so it lives beside [design], not in it; the vault
/// records it in the build's option point, not the design id.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Yosys {
    #[serde(default)]
    flags: String,
}

/// `[sim]`: the testbench `shortshift sim` compiles and runs.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SimDecl {
    pub top: String,
    #[serde(default)]
    pub sources: Vec<String>,
    pub tool: Option<String>,
    #[serde(default)]
    pub flags: Vec<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub default: String,
    pub choices: Option<Vec<String>>,
}

#[derive(Debug)]
pub struct DesignDecl {
    pub top: String,
    pub sources: Vec<String>,
    /// non-HDL design inputs (firmware images — the vault's data leaves).
    pub data: Vec<String>,
    pub xdc: Option<String>,
    pub part: String,
    pub plan: Option<String>,
    pub prepare: Option<String>,
    pub params: BTreeMap<String, Param>,
    /// `[yosys] flags`, whitespace-normalized; None when absent or empty.
    pub yosys_flags: Option<String>,
}

impl DesignDecl {
    /// Parse a project's declaration. Hard errors name what is missing or malformed —
    /// there is deliberately NO fallback to scraping the Makefile.
    pub fn parse(text: &str, origin: &str) -> Result<DesignDecl, String> {
        let f: File = toml::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        for (name, block) in [
            ("toolchain", &f.toolchain),
            ("build", &f.build),
            ("profile", &f.profile),
        ] {
            if block.is_some() {
                eprintln!(
                    "shortshift: {origin}: legacy [{name}] is ignored; use [design] for \
                     design inputs, --toolchain/--flow for selection, and the \
                     options-schema environment variables for build knobs"
                );
            }
        }
        let d = f.design.ok_or_else(|| {
            format!("{origin} has no [design] block — declare top/sources (schema)")
        })?;
        if d.sources.is_empty() && d.prepare.is_none() {
            return Err(format!(
                "{origin}: [design] sources is empty (allowed only when prepare supplies \
                 them via build/prepared.toml)"
            ));
        }
        let yosys_flags = f
            .yosys
            .map(|y| y.flags.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|s| !s.is_empty());
        if let Some(fl) = &yosys_flags
            && fl.chars().any(|c| "'\"`$;&|<>\\".contains(c))
        {
            return Err(format!(
                "{origin}: [yosys] flags {fl:?} may not contain quotes or shell syntax"
            ));
        }
        let params = f.params.unwrap_or_default();
        for (name, p) in &params {
            if let Some(ch) = &p.choices
                && !ch.contains(&p.default)
            {
                return Err(format!(
                    "{origin}: param {name} default {:?} is not among its choices {ch:?}",
                    p.default
                ));
            }
        }
        Ok(DesignDecl {
            top: d.top,
            sources: d.sources,
            data: d.data,
            xdc: d.xdc,
            part: d.part.unwrap_or_else(|| DEFAULT_PART.to_string()),
            plan: d.plan,
            prepare: d.prepare,
            params,
            yosys_flags,
        })
    }

    /// The project's `[sim]` block, if it declares one.
    pub fn parse_sim(text: &str, origin: &str) -> Result<Option<SimDecl>, String> {
        let f: File = toml::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        Ok(f.sim)
    }

    pub fn load(project: &Path) -> Result<DesignDecl, String> {
        let path = project.join("shortshift.toml");
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "cannot read {} — every project declares its design there \
                 (no Makefile-scraping fallback): {e}",
                path.display()
            )
        })?;
        let mut d = Self::parse(&text, &path.display().to_string())?;
        // globs and folders expanded, packages before their users (sources.rs)
        d.sources = crate::sources::resolve(project, &d.sources)?;
        Ok(d)
    }

    /// Resolve `--param` overrides against the declaration: unknown names and
    /// out-of-choices values are hard errors; unset params take their defaults.
    pub fn resolve_params(
        &self,
        overrides: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        for k in overrides.keys() {
            if !self.params.contains_key(k) {
                return Err(format!(
                    "unknown param {k:?} — declared params: {:?}",
                    self.params.keys().collect::<Vec<_>>()
                ));
            }
        }
        let mut out = BTreeMap::new();
        for (name, p) in &self.params {
            let v = overrides
                .get(name)
                .cloned()
                .unwrap_or_else(|| p.default.clone());
            if let Some(ch) = &p.choices
                && !ch.contains(&v)
            {
                return Err(format!("param {name}={v:?} not among choices {ch:?}"));
            }
            out.insert(name.clone(), v);
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "tests/design_decl_tests.rs"]
mod tests;
