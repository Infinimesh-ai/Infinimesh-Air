use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const AIR_SYSTEM_BUS_NAME: &str = "com.infinimesh.Air.System";
pub const AIR_SYSTEM_OBJECT_PATH: &str = "/com/infinimesh/Air/System";
pub const AIR_SYSTEM_INTERFACE: &str = "com.infinimesh.Air.System1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemHealth {
    pub schema: u32,
    pub component: String,
    pub version: String,
    pub uid: Option<u32>,
    pub dbus_ready: bool,
    pub mutation_backend_ready: bool,
    pub ubuntu_packages_backend_ready: bool,
    #[serde(default)]
    pub ubuntu_packages_installed: bool,
    #[serde(default)]
    pub system_services_backend_ready: bool,
    #[serde(default)]
    pub component_backend_ready: bool,
    #[serde(default)]
    pub active_manifest_epoch: Option<u64>,
    #[serde(default)]
    pub network_backend_ready: bool,
    #[serde(default)]
    pub owner_backend_ready: bool,
    #[serde(default)]
    pub registered_owner_uid: Option<u32>,
    pub accepts_shell: bool,
    pub authorization: String,
}

impl SystemHealth {
    pub fn new(version: impl Into<String>, uid: Option<u32>) -> Self {
        Self {
            schema: 1,
            component: "air-sysd".into(),
            version: version.into(),
            uid,
            dbus_ready: true,
            mutation_backend_ready: false,
            ubuntu_packages_backend_ready: false,
            ubuntu_packages_installed: false,
            system_services_backend_ready: false,
            component_backend_ready: false,
            active_manifest_epoch: None,
            network_backend_ready: false,
            owner_backend_ready: false,
            registered_owner_uid: None,
            accepts_shell: false,
            authorization: "active local owner session plus polkit".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentState {
    pub schema: u32,
    pub component_id: String,
    #[serde(default = "default_true")]
    pub available: bool,
    #[serde(default = "default_true")]
    pub required: bool,
    pub installed: bool,
    pub managed_by_air: bool,
    pub manifest_version: Option<u64>,
    pub versions: BTreeMap<String, Option<String>>,
}

impl ComponentState {
    pub fn needs_install(&self) -> bool {
        self.available && !self.installed
    }

    pub fn required_but_unavailable(&self) -> bool {
        self.required && !self.available
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagedServiceState {
    pub schema: u32,
    pub service_id: String,
    pub unit: String,
    pub enabled: bool,
    pub running: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_never_claims_mutations_before_the_backend_is_connected() {
        let health = SystemHealth::new("0.1.0", Some(0));
        assert!(health.dbus_ready);
        assert!(!health.mutation_backend_ready);
        assert!(!health.ubuntu_packages_backend_ready);
        assert!(!health.ubuntu_packages_installed);
        assert!(!health.system_services_backend_ready);
        assert!(!health.component_backend_ready);
        assert_eq!(health.active_manifest_epoch, None);
        assert!(!health.network_backend_ready);
        assert!(!health.owner_backend_ready);
        assert_eq!(health.registered_owner_uid, None);
        assert!(!health.accepts_shell);
    }

    #[test]
    fn legacy_component_state_remains_available_and_required() {
        let state: ComponentState = serde_json::from_value(serde_json::json!({
            "schema": 1,
            "component_id": "codex_cli",
            "installed": false,
            "managed_by_air": false,
            "manifest_version": null,
            "versions": {}
        }))
        .unwrap();

        assert!(state.available);
        assert!(state.required);
        assert!(state.needs_install());
        assert!(!state.required_but_unavailable());
    }
}
