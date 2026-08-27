use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use thiserror::Error;
use url::Url;

pub const MANIFEST_SCHEMA: u32 = 1;
pub const TARGET_PLATFORM: &str = "ubuntu-26.04-amd64";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedManifest {
    pub manifest: CompatibilityManifest,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompatibilityManifest {
    pub schema: u32,
    pub release_epoch: u64,
    pub platform: String,
    pub components: BTreeMap<String, ManifestComponent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestComponent {
    pub version: Option<String>,
    pub commit: Option<String>,
    pub source: Option<Url>,
    pub apt_source: Option<Url>,
    pub discovery: Option<Url>,
    pub sha256: Option<String>,
    pub install: Option<InstallRecipe>,
    #[serde(default)]
    pub required: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstallRecipe {
    DebianPackage { package: String },
    Executable { command: String },
    ExecutableTarGz { command: String, member: String },
    RimeData,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedManifest {
    pub release_epoch: u64,
    pub platform: String,
    pub component_count: usize,
    pub key_fingerprint: String,
}

pub struct ManifestVerifier {
    key: VerifyingKey,
    minimum_epoch: u64,
    recovery_mode: bool,
}

impl ManifestVerifier {
    pub fn new(key: VerifyingKey, minimum_epoch: u64) -> Self {
        Self {
            key,
            minimum_epoch,
            recovery_mode: false,
        }
    }

    pub fn with_recovery_mode(mut self, enabled: bool) -> Self {
        self.recovery_mode = enabled;
        self
    }

    pub fn verify(&self, signed: &SignedManifest) -> Result<VerifiedManifest, ManifestError> {
        signed.manifest.validate()?;
        if signed.manifest.release_epoch < self.minimum_epoch && !self.recovery_mode {
            return Err(ManifestError::EpochRollback {
                received: signed.manifest.release_epoch,
                minimum: self.minimum_epoch,
            });
        }

        let canonical = serde_jcs::to_vec(&signed.manifest)
            .map_err(|error| ManifestError::Canonicalization(error.to_string()))?;
        let signature_bytes = BASE64
            .decode(&signed.signature)
            .map_err(|_| ManifestError::InvalidSignatureEncoding)?;
        let signature = Signature::from_slice(&signature_bytes)
            .map_err(|_| ManifestError::InvalidSignatureEncoding)?;
        self.key
            .verify(&canonical, &signature)
            .map_err(|_| ManifestError::SignatureMismatch)?;

        Ok(VerifiedManifest {
            release_epoch: signed.manifest.release_epoch,
            platform: signed.manifest.platform.clone(),
            component_count: signed.manifest.components.len(),
            key_fingerprint: key_fingerprint(&self.key),
        })
    }
}

impl CompatibilityManifest {
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ManifestError::UnsupportedSchema(self.schema));
        }
        if self.release_epoch == 0 {
            return Err(ManifestError::InvalidEpoch);
        }
        if self.platform != TARGET_PLATFORM {
            return Err(ManifestError::UnsupportedPlatform(self.platform.clone()));
        }
        if self.components.is_empty() {
            return Err(ManifestError::EmptyComponents);
        }

        for (id, component) in &self.components {
            component.validate(id)?;
        }
        Ok(())
    }

    pub fn component(&self, id: &str) -> Result<&ManifestComponent, ManifestError> {
        self.components
            .get(id)
            .filter(|component| component.enabled)
            .ok_or_else(|| ManifestError::ComponentUnavailable(id.to_owned()))
    }
}

impl ManifestComponent {
    fn validate(&self, id: &str) -> Result<(), ManifestError> {
        if self.required && !self.enabled {
            return Err(ManifestError::RequiredComponentDisabled(id.to_owned()));
        }
        let pinned_version = self.version.as_deref().is_some_and(valid_pin);
        let pinned_commit = self.commit.as_deref().is_some_and(|commit| {
            commit.len() == 40
                && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
                && !commit.bytes().all(|byte| byte == b'0')
        });
        if !pinned_version && !pinned_commit {
            return Err(ManifestError::UnpinnedComponent(id.to_owned()));
        }

        if let Some(hash) = &self.sha256
            && (hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err(ManifestError::InvalidSha256(id.to_owned()));
        }
        if self.source.is_some() && self.sha256.is_none() {
            return Err(ManifestError::MissingSha256(id.to_owned()));
        }
        if self.enabled && self.source.is_some() && self.install.is_none() {
            return Err(ManifestError::MissingInstallRecipe(id.to_owned()));
        }
        if let Some(recipe) = &self.install {
            validate_install_recipe(id, recipe)?;
        }

        for url in [&self.source, &self.apt_source, &self.discovery]
            .into_iter()
            .flatten()
        {
            validate_component_source(id, url)?;
        }
        Ok(())
    }

    pub fn verify_artifact(&self, id: &str, bytes: &[u8]) -> Result<(), ManifestError> {
        let expected = self
            .sha256
            .as_deref()
            .ok_or_else(|| ManifestError::MissingSha256(id.to_owned()))?;
        let actual = hex::encode(Sha256::digest(bytes));
        if actual.eq_ignore_ascii_case(expected) {
            Ok(())
        } else {
            Err(ManifestError::ArtifactHashMismatch {
                component: id.to_owned(),
                expected: expected.to_owned(),
                actual,
            })
        }
    }
}

fn validate_install_recipe(id: &str, recipe: &InstallRecipe) -> Result<(), ManifestError> {
    if let InstallRecipe::ExecutableTarGz { member, .. } = recipe
        && !valid_archive_member(member)
    {
        return Err(ManifestError::InvalidInstallRecipe(id.to_owned()));
    }
    let valid = match (id, recipe) {
        ("chatgpt_desktop", InstallRecipe::DebianPackage { package }) => {
            matches!(package.as_str(), "chatgpt" | "chatgpt-desktop")
        }
        (
            "codex_cli",
            InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. },
        ) => command == "codex",
        ("claude_desktop", InstallRecipe::DebianPackage { package }) => package == "claude-desktop",
        (
            "claude_code",
            InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. },
        ) => command == "claude",
        ("cc_switch", InstallRecipe::DebianPackage { package }) => package == "cc-switch",
        (
            "happy_infinimesh",
            InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. },
        ) => command == "happy-infinimesh",
        ("v2raya", InstallRecipe::DebianPackage { package }) => package == "v2raya",
        ("v2ray_core", InstallRecipe::DebianPackage { package }) => {
            matches!(package.as_str(), "xray" | "v2ray")
        }
        ("rime_ice", InstallRecipe::RimeData) => true,
        ("rustdesk", InstallRecipe::DebianPackage { package }) => package == "rustdesk",
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(ManifestError::InvalidInstallRecipe(id.to_owned()))
    }
}

fn valid_archive_member(member: &str) -> bool {
    !member.is_empty()
        && member.len() <= 240
        && !member.starts_with('/')
        && member
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && member
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
}

pub fn verifying_key_from_bytes(bytes: &[u8]) -> Result<VerifyingKey, ManifestError> {
    let array: [u8; 32] = bytes
        .try_into()
        .map_err(|_| ManifestError::InvalidPublicKey)?;
    VerifyingKey::from_bytes(&array).map_err(|_| ManifestError::InvalidPublicKey)
}

fn default_true() -> bool {
    true
}

fn valid_pin(value: &str) -> bool {
    !value.trim().is_empty()
        && value != "latest"
        && value != "stable"
        && !value.starts_with("REPLACE")
        && !value.contains(['<', '>', '*'])
}

pub fn validate_component_source(id: &str, url: &Url) -> Result<(), ManifestError> {
    if url.scheme() != "https" {
        return Err(ManifestError::InsecureSource(id.to_owned()));
    }
    let host = url
        .host_str()
        .ok_or_else(|| ManifestError::InvalidSource(id.to_owned()))?
        .to_ascii_lowercase();
    let allowed = allowed_hosts(id);
    if !allowed.iter().any(|candidate| host == *candidate) {
        Err(ManifestError::UnofficialSource {
            component: id.to_owned(),
            host,
        })
    } else if matches!(host.as_str(), "github.com" | "codeload.github.com")
        && !allowed_github_path(id, url.path())
    {
        Err(ManifestError::UnofficialSourcePath {
            component: id.to_owned(),
            path: url.path().to_owned(),
        })
    } else {
        Ok(())
    }
}

fn allowed_github_path(id: &str, path: &str) -> bool {
    let prefix = match id {
        "codex_cli" => "/openai/codex/",
        "cc_switch" => "/farion1231/cc-switch/",
        "v2ray_core" if path.starts_with("/XTLS/Xray-core/") => return true,
        "v2ray_core" => "/v2fly/v2ray-core/",
        "rime_ice" => "/iDvel/rime-ice/",
        "rustdesk" => "/rustdesk/rustdesk/",
        _ => return false,
    };
    path.starts_with(prefix)
}

fn allowed_hosts(id: &str) -> &'static [&'static str] {
    match id {
        "chatgpt_desktop" => &["persistent.oaistatic.com", "learn.chatgpt.com"],
        "codex_cli" => &[
            "github.com",
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
            "registry.npmjs.org",
            "developers.openai.com",
        ],
        "claude_desktop" | "claude_code" => {
            &["claude.ai", "downloads.claude.ai", "docs.anthropic.com"]
        }
        "cc_switch" => &[
            "github.com",
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
        ],
        "v2raya" => &["apt.v2raya.org"],
        "v2ray_core" => &[
            "github.com",
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
        ],
        "rime_ice" => &["github.com", "codeload.github.com"],
        "rustdesk" => &[
            "github.com",
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
        ],
        "happy_infinimesh" => &["apt.infinimesh.ai"],
        _ => &[],
    }
}

fn key_fingerprint(key: &VerifyingKey) -> String {
    let digest = Sha256::digest(key.as_bytes());
    hex::encode(&digest[..12])
}

#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("unsupported manifest schema {0}")]
    UnsupportedSchema(u32),
    #[error("release_epoch must be positive")]
    InvalidEpoch,
    #[error("manifest platform is not supported: {0}")]
    UnsupportedPlatform(String),
    #[error("manifest contains no components")]
    EmptyComponents,
    #[error("required component {0} cannot be disabled")]
    RequiredComponentDisabled(String),
    #[error("component {0} does not have an immutable version or full commit")]
    UnpinnedComponent(String),
    #[error("component {0} has an invalid SHA-256")]
    InvalidSha256(String),
    #[error("component {0} has a binary source but no SHA-256")]
    MissingSha256(String),
    #[error("enabled component {0} has a binary source but no structured install recipe")]
    MissingInstallRecipe(String),
    #[error("component {0} has an install recipe outside the built-in allowlist")]
    InvalidInstallRecipe(String),
    #[error("component {0} source must use HTTPS")]
    InsecureSource(String),
    #[error("component {0} has an invalid source URL")]
    InvalidSource(String),
    #[error("component {component} source host is not allowlisted: {host}")]
    UnofficialSource { component: String, host: String },
    #[error("component {component} source path is not an allowlisted upstream project: {path}")]
    UnofficialSourcePath { component: String, path: String },
    #[error("manifest release_epoch {received} is below the recorded epoch {minimum}")]
    EpochRollback { received: u64, minimum: u64 },
    #[error("manifest cannot be JCS-normalized: {0}")]
    Canonicalization(String),
    #[error("manifest signature is not valid base64 Ed25519 data")]
    InvalidSignatureEncoding,
    #[error("manifest signature does not match the trusted key")]
    SignatureMismatch,
    #[error("trusted manifest key must contain exactly 32 raw Ed25519 bytes")]
    InvalidPublicKey,
    #[error("component is disabled or missing: {0}")]
    ComponentUnavailable(String),
    #[error("component {component} artifact hash mismatch: expected {expected}, got {actual}")]
    ArtifactHashMismatch {
        component: String,
        expected: String,
        actual: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn unsigned_manifest() -> CompatibilityManifest {
        CompatibilityManifest {
            schema: 1,
            release_epoch: 2_026_082_401,
            platform: TARGET_PLATFORM.into(),
            components: BTreeMap::from([(
                "rustdesk".into(),
                ManifestComponent {
                    version: Some("1.4.1".into()),
                    commit: None,
                    source: Some(
                        "https://github.com/rustdesk/rustdesk/releases/download/1.4.1/rustdesk.deb"
                            .parse()
                            .unwrap(),
                    ),
                    apt_source: None,
                    discovery: None,
                    sha256: Some(hex::encode(Sha256::digest(b"official-package"))),
                    install: Some(InstallRecipe::DebianPackage {
                        package: "rustdesk".into(),
                    }),
                    required: true,
                    enabled: true,
                },
            )]),
        }
    }

    fn signed_manifest() -> (SignedManifest, VerifyingKey) {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let manifest = unsigned_manifest();
        let canonical = serde_jcs::to_vec(&manifest).unwrap();
        let signature = BASE64.encode(signing.sign(&canonical).to_bytes());
        (
            SignedManifest {
                manifest,
                signature,
            },
            signing.verifying_key(),
        )
    }

    #[test]
    fn verifies_jcs_ed25519_signature_and_artifact() {
        let (signed, key) = signed_manifest();
        let result = ManifestVerifier::new(key, 2_026_082_400)
            .verify(&signed)
            .unwrap();
        assert_eq!(result.component_count, 1);
        signed
            .manifest
            .component("rustdesk")
            .unwrap()
            .verify_artifact("rustdesk", b"official-package")
            .unwrap();
    }

    #[test]
    fn rejects_release_epoch_rollback() {
        let (signed, key) = signed_manifest();
        let error = ManifestVerifier::new(key, 2_026_082_402)
            .verify(&signed)
            .unwrap_err();
        assert!(matches!(error, ManifestError::EpochRollback { .. }));
    }

    #[test]
    fn rejects_unofficial_component_source() {
        let mut manifest = unsigned_manifest();
        manifest.components.get_mut("rustdesk").unwrap().source = Some(
            "https://downloads.example.com/rustdesk.deb"
                .parse()
                .unwrap(),
        );
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::UnofficialSource { .. })
        ));
    }

    #[test]
    fn rejects_github_artifacts_from_the_wrong_upstream_project() {
        let mut manifest = unsigned_manifest();
        let component = manifest.components.remove("rustdesk").unwrap();
        manifest.components.insert(
            "codex_cli".into(),
            ManifestComponent {
                version: Some("1.2.3".into()),
                source: Some(
                    "https://github.com/example/codex/releases/download/1.2.3/codex.tar.gz"
                        .parse()
                        .unwrap(),
                ),
                install: Some(InstallRecipe::ExecutableTarGz {
                    command: "codex".into(),
                    member: "codex".into(),
                }),
                ..component
            },
        );
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::UnofficialSourcePath { .. })
        ));
    }

    #[test]
    fn rejects_archive_members_and_commands_outside_the_closed_recipe() {
        let mut manifest = unsigned_manifest();
        let component = manifest.components.remove("rustdesk").unwrap();
        manifest.components.insert(
            "codex_cli".into(),
            ManifestComponent {
                version: Some("1.2.3".into()),
                source: Some(
                    "https://github.com/openai/codex/releases/download/1.2.3/codex.tar.gz"
                        .parse()
                        .unwrap(),
                ),
                install: Some(InstallRecipe::ExecutableTarGz {
                    command: "shell".into(),
                    member: "../bin/codex".into(),
                }),
                ..component
            },
        );
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::InvalidInstallRecipe(_))
        ));
    }

    #[test]
    fn rejects_required_but_disabled_components() {
        let mut manifest = unsigned_manifest();
        manifest.components.get_mut("rustdesk").unwrap().enabled = false;
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::RequiredComponentDisabled(component)) if component == "rustdesk"
        ));
    }

    #[test]
    fn ubuntu_release_candidate_is_valid() {
        let manifest: CompatibilityManifest = serde_json::from_str(include_str!(
            "../../../manifests/ubuntu-26.04-amd64.release-candidate.json"
        ))
        .unwrap();
        manifest.validate().unwrap();
        assert!(manifest.component("chatgpt_desktop").unwrap().required);
        assert!(manifest.component("codex_cli").unwrap().required);
        assert!(manifest.component("claude_code").unwrap().required);
    }
}
