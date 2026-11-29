mod dns;
mod error;
mod model;
mod paths;
mod proxy;
mod service;
mod store;
mod validation;

pub use dns::{DnsConfigOptions, build_corefile};
pub use error::{CoreError, CoreResult};
pub use model::{
    ApplyResult, ApplyStatus, Diagnostic, DiagnosticStatus, DomainMapping, LAUNCH_ON_LOGIN_KEY,
    MappingInput, MappingPatch, Settings,
};
pub use paths::default_state_dir;
pub use proxy::{ProxyConfigOptions, build_proxy_config};
pub use service::DomainService;
pub use store::SettingsStore;
pub use validation::{
    normalize_hostname, validate_hostname, validate_mapping, validate_network, validate_settings,
};
