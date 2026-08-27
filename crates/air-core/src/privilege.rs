use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComponentId {
    UbuntuPackages,
    AirPackages,
    ChatgptDesktop,
    CodexCli,
    ClaudeDesktop,
    ClaudeCode,
    CcSwitch,
    HappyInfinimesh,
    V2raya,
    V2rayCore,
    Openvpn,
    RimeIce,
    Rustdesk,
}

impl std::str::FromStr for ComponentId {
    type Err = UnknownComponent;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ubuntu_packages" => Ok(Self::UbuntuPackages),
            "air_packages" => Ok(Self::AirPackages),
            "chatgpt_desktop" => Ok(Self::ChatgptDesktop),
            "codex_cli" => Ok(Self::CodexCli),
            "claude_desktop" => Ok(Self::ClaudeDesktop),
            "claude_code" => Ok(Self::ClaudeCode),
            "cc_switch" => Ok(Self::CcSwitch),
            "happy_infinimesh" => Ok(Self::HappyInfinimesh),
            "v2raya" => Ok(Self::V2raya),
            "v2ray_core" => Ok(Self::V2rayCore),
            "openvpn" => Ok(Self::Openvpn),
            "rime_ice" => Ok(Self::RimeIce),
            "rustdesk" => Ok(Self::Rustdesk),
            _ => Err(UnknownComponent(value.into())),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown component id: {0}")]
pub struct UnknownComponent(pub String);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServiceId {
    AirDeviced,
    AirAgentd,
    AirSysd,
    HappyInfinimesh,
    V2raya,
    Rustdesk,
}

impl std::str::FromStr for ServiceId {
    type Err = UnknownService;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "air_deviced" => Ok(Self::AirDeviced),
            "air_agentd" => Ok(Self::AirAgentd),
            "air_sysd" => Ok(Self::AirSysd),
            "happy_infinimesh" => Ok(Self::HappyInfinimesh),
            "v2raya" => Ok(Self::V2raya),
            "rustdesk" => Ok(Self::Rustdesk),
            _ => Err(UnknownService(value.into())),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown service id: {0}")]
pub struct UnknownService(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "method", content = "parameters", rename_all = "snake_case")]
pub enum PrivilegedRequest {
    RegisterOwner {
        owner_uid: u32,
    },
    InstallComponent {
        component_id: ComponentId,
        manifest_version: u64,
    },
    RemoveComponent {
        component_id: ComponentId,
        preserve_user_data: bool,
    },
    SetServiceState {
        service_id: ServiceId,
        enabled: bool,
        running: bool,
    },
    ImportOpenVpn {
        profile_contents: Vec<u8>,
        profile_name: String,
    },
    ActivateNetworkChain {
        openvpn_profile_id: String,
        v2raya_node_id: String,
        policy_id: String,
    },
    ActivateTransparentProxy {
        v2raya_node_id: String,
        policy_id: String,
    },
    DeactivateNetworkMode {
        transaction_id: String,
    },
    RestoreNetworkSnapshot {
        snapshot_id: String,
    },
    GetSystemHealth,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorizationContext {
    pub subject_uid: u32,
    pub owner_uid: u32,
    pub active_session: bool,
    pub local_session: bool,
    pub polkit_authorized: bool,
}

pub fn authorize_privileged(context: AuthorizationContext) -> Result<(), AuthorizationError> {
    if context.subject_uid != context.owner_uid {
        return Err(AuthorizationError::WrongOwner);
    }
    if !context.local_session || !context.active_session {
        return Err(AuthorizationError::RemoteOrInactive);
    }
    if !context.polkit_authorized {
        return Err(AuthorizationError::PolkitRequired);
    }
    Ok(())
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthorizationError {
    #[error("the caller does not match the registered owner UID")]
    WrongOwner,
    #[error("privileged actions require an active local session")]
    RemoteOrInactive,
    #[error("polkit authorization is required")]
    PolkitRequired,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_subject_cannot_receive_privilege() {
        let result = authorize_privileged(AuthorizationContext {
            subject_uid: 1000,
            owner_uid: 1000,
            active_session: true,
            local_session: false,
            polkit_authorized: true,
        });
        assert_eq!(result, Err(AuthorizationError::RemoteOrInactive));
    }

    #[test]
    fn local_owner_still_requires_polkit() {
        let result = authorize_privileged(AuthorizationContext {
            subject_uid: 1000,
            owner_uid: 1000,
            active_session: true,
            local_session: true,
            polkit_authorized: false,
        });
        assert_eq!(result, Err(AuthorizationError::PolkitRequired));
    }

    #[test]
    fn component_ids_are_parsed_from_the_dbus_wire_format() {
        use std::str::FromStr;

        assert_eq!(
            ComponentId::from_str("ubuntu_packages"),
            Ok(ComponentId::UbuntuPackages)
        );
        assert!(ComponentId::from_str("arbitrary_shell").is_err());
    }

    #[test]
    fn service_ids_are_parsed_from_the_dbus_wire_format() {
        use std::str::FromStr;

        assert_eq!(
            ServiceId::from_str("air_deviced"),
            Ok(ServiceId::AirDeviced)
        );
        assert!(ServiceId::from_str("ssh.service").is_err());
    }
}
