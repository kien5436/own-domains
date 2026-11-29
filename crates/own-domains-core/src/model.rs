use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainMapping {
    pub id: String,
    pub hostname: String,
    pub upstream_port: u16,
    pub tls: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub schema_version: u32,
    pub revision: u64,
    pub lan_address: String,
    pub upstream_dns: Vec<String>,
    pub mappings: Vec<DomainMapping>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            revision: 0,
            lan_address: String::new(),
            upstream_dns: vec!["1.1.1.1".into(), "9.9.9.9".into()],
            mappings: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// Login-item toggle persisted in the flattened `extra` map so schema v1
/// payloads without the key keep deserializing with a default of false.
pub const LAUNCH_ON_LOGIN_KEY: &str = "launchOnLogin";

impl Settings {
    pub fn launch_on_login(&self) -> bool {
        self.extra
            .get(LAUNCH_ON_LOGIN_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_launch_on_login(&mut self, enabled: bool) {
        self.extra
            .insert(LAUNCH_ON_LOGIN_KEY.into(), serde_json::Value::Bool(enabled));
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingInput {
    #[serde(default)]
    pub id: Option<String>,
    pub hostname: String,
    pub upstream_port: u32,
    pub tls: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingPatch {
    pub hostname: Option<String>,
    pub upstream_port: Option<u32>,
    pub tls: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ApplyStatus {
    Applied,
    Pending,
    Error,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub desired_revision: u64,
    pub applied_revision: u64,
    pub status: ApplyStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticStatus {
    Ok,
    Warning,
    Error,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub code: String,
    pub status: DiagnosticStatus,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}
