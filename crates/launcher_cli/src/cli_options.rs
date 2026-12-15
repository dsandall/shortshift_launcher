//! Validate shared CLI inputs before preparation, builds, or measurements start.

use std::collections::BTreeMap;

pub fn assignments(values: &[String], flag: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for value in values {
        let (name, value) = value
            .split_once('=')
            .filter(|(name, _)| !name.is_empty())
            .ok_or_else(|| format!("{flag} wants name=value, got {value:?}"))?;
        if out.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("{flag} {name} given twice — one value per name"));
        }
    }
    Ok(out)
}

/// OpenXC7 currently collects its default monolithic configuration serially.
/// Reject unsupported requests before the collector checks the host or runs tools.
#[derive(Default)]
pub struct Openxc7CollectOptions<'a> {
    pub params: &'a [String],
    pub knobs: &'a [String],
    pub floorplan: Option<&'a str>,
    pub fp_scope: Option<&'a str>,
    pub only: Option<&'a str>,
    pub remeasure: bool,
    pub oracle_jobs: Option<usize>,
}

impl Openxc7CollectOptions<'_> {
    /// The engine a collect runs: `--only legacy` collects the legacy nextpnr-xilinx flow.
    pub fn family(&self) -> crate::chipdb::Family {
        if self.only == Some("legacy") {
            crate::chipdb::Family::Legacy
        } else {
            crate::chipdb::Family::Himbaechel
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let unsupported = [
            (!self.params.is_empty(), "--param"),
            (!self.knobs.is_empty(), "--knob"),
            (self.floorplan.is_some(), "--floorplan"),
            (self.fp_scope.is_some(), "--fp-scope"),
            (
                !matches!(self.only, None | Some("openxc7") | Some("legacy")),
                "--only (other than openxc7 or legacy)",
            ),
            (self.remeasure, "--remeasure"),
            (self.oracle_jobs.is_some(), "--oracle-jobs"),
        ];
        let flags: Vec<_> = unsupported
            .into_iter()
            .filter_map(|(present, flag)| present.then_some(flag))
            .collect();
        if flags.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "openxc7 vault collect does not support {}; it collects the default \
                 monolithic configuration. Remove these options or use --toolchain opensstore",
                flags.join(", ")
            ))
        }
    }
}

#[cfg(test)]
#[path = "tests/cli_options_tests.rs"]
mod tests;
