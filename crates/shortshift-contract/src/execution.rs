//! The execution config (`runtime.toml`): where each tool runs and where its data lives.
//!
//! Tools and data are maps keyed by the toolchain's names, so the TOML is the same shape a
//! toolchain's typed reader sees (`[tools.<name>]`, `[data] <name> = …`). A toolchain
//! checks its own invariants (which tools must exist, which run as one unit) on load.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Where a tool runs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Native,
    Container,
}

/// `binary` is optional on the wire: a container tool resolves by name on the image PATH.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub backend: ExecutionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python_home: Option<String>,
}

impl Tool {
    /// A tool in a container; `image` None inherits the toolchain's shared image.
    pub fn container(image: Option<&str>) -> Self {
        Tool {
            backend: ExecutionMode::Container,
            binary: None,
            image: image.map(str::to_string),
            python: None,
            python_home: None,
        }
    }

    /// A tool run directly, at `binary`.
    pub fn native(binary: &str, python: Option<&str>) -> Self {
        Tool {
            backend: ExecutionMode::Native,
            binary: Some(binary.to_string()),
            image: None,
            python: python.map(str::to_string),
            python_home: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub workspace: PathBuf,
    /// Set when the toolchain itself runs inside its image: that image's docker ID. It
    /// stands in for `docker image inspect` in keys that hash the image ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_image_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub workdir: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub manifest: PathBuf,
}

/// The whole `runtime.toml`. Optional sections are omitted when absent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionConfig {
    pub execution: Execution,
    pub tools: BTreeMap<String, Tool>,
    pub data: BTreeMap<String, PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
}

impl ExecutionConfig {
    /// Native tools state a binary, and an in-image run has only native tools. A
    /// toolchain adds its own checks on load.
    pub fn validate(&self) -> Result<(), String> {
        for (name, t) in &self.tools {
            if t.backend == ExecutionMode::Native && t.binary.is_none() {
                return Err(format!("[tools.{name}] backend = native requires a `binary`"));
            }
            if self.execution.in_image_id.is_some() && t.backend != ExecutionMode::Native {
                return Err(format!(
                    "[execution] in_image_id requires every tool native; [tools.{name}] is not"
                ));
            }
        }
        Ok(())
    }
}
