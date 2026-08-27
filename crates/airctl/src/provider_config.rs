use crate::state::{config_directory, write_private_atomic};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use toml_edit::{DocumentMut, Item, Table, value};
use url::Url;
use zeroize::Zeroize;

const INTENT_SCHEMA: u32 = 1;
const AIR_CODEX_PROVIDER: &str = "infinimesh_openai";
const SECRET_SERVICE: &str = "infinimesh-air";
const CODEX_SECRET_PROVIDER: &str = "codex";
const CLAUDE_SECRET_PROVIDER: &str = "claude";
const CLAUDE_API_KEY_HELPER: &str = "/usr/bin/airctl provider claude-key-helper";
const MAX_INPUT_BYTES: u64 = 16 * 1024;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodexAuthMethod {
    Chatgpt,
    ApiKey,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodexPermissions {
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodexApplyState {
    NotConfigured,
    PendingInstall,
    PendingApply,
    Applied,
    AwaitingLogin,
    Error,
}

#[derive(Deserialize)]
pub struct ConfigureCodexInput {
    pub auth_method: CodexAuthMethod,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    pub permissions: CodexPermissions,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CodexIntent {
    schema: u32,
    auth_method: CodexAuthMethod,
    model: Option<String>,
    base_url: Option<String>,
    permissions: CodexPermissions,
    status: CodexApplyState,
    api_key_staged: bool,
    detail: String,
    updated_at: u64,
}

#[derive(Debug, Serialize)]
pub struct CodexConfigurationStatus {
    schema: u32,
    status: CodexApplyState,
    auth_method: Option<CodexAuthMethod>,
    model: Option<String>,
    base_url: Option<String>,
    permissions: Option<CodexPermissions>,
    codex_installed: bool,
    login_detected: bool,
    api_key_staged: bool,
    detail: String,
    updated_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeAuthMethod {
    ClaudeAccount,
    ApiKey,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClaudePermissions {
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Deserialize)]
pub struct ConfigureClaudeInput {
    pub auth_method: ClaudeAuthMethod,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    pub permissions: ClaudePermissions,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ClaudeIntent {
    schema: u32,
    auth_method: ClaudeAuthMethod,
    model: Option<String>,
    base_url: Option<String>,
    permissions: ClaudePermissions,
    status: CodexApplyState,
    api_key_stored: bool,
    detail: String,
    updated_at: u64,
}

#[derive(Debug, Serialize)]
pub struct ClaudeConfigurationStatus {
    schema: u32,
    status: CodexApplyState,
    auth_method: Option<ClaudeAuthMethod>,
    model: Option<String>,
    base_url: Option<String>,
    permissions: Option<ClaudePermissions>,
    claude_installed: bool,
    login_detected: bool,
    api_key_stored: bool,
    detail: String,
    updated_at: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct PendingProviderConfigurations {
    schema: u32,
    codex: CodexConfigurationStatus,
    claude: ClaudeConfigurationStatus,
}

pub fn read_configure_input() -> Result<ConfigureCodexInput> {
    read_json_input("Codex")
}

pub fn read_claude_configure_input() -> Result<ConfigureClaudeInput> {
    read_json_input("Claude Code")
}

fn read_json_input<T: for<'de> Deserialize<'de>>(provider: &str) -> Result<T> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read {provider} configuration input"))?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        bytes.zeroize();
        bail!("{provider} configuration input exceeds 16 KiB")
    }
    let parsed = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("{provider} configuration input is not valid JSON"));
    bytes.zeroize();
    parsed
}

pub fn configure_codex(mut input: ConfigureCodexInput) -> Result<CodexConfigurationStatus> {
    let previous = load_intent()?;
    let model = validate_optional_text(input.model.take(), "model", 128)?;
    let base_url = validate_base_url(input.base_url.take())?;
    let previous_key_staged = previous
        .as_ref()
        .is_some_and(|intent| intent.api_key_staged);
    let mut api_key_staged = previous_key_staged && input.auth_method == CodexAuthMethod::ApiKey;

    match input.auth_method {
        CodexAuthMethod::ApiKey => {
            if let Some(mut key) = input.api_key.take().filter(|key| !key.is_empty()) {
                if let Err(error) = validate_api_key(&key) {
                    key.zeroize();
                    return Err(error);
                }
                let stored = store_secret(
                    CODEX_SECRET_PROVIDER,
                    "Infinimesh Air Codex API key",
                    key.as_bytes(),
                );
                key.zeroize();
                stored?;
                api_key_staged = true;
            } else if !api_key_staged
                && !(previous.as_ref().is_some_and(|intent| {
                    intent.auth_method == CodexAuthMethod::ApiKey
                        && intent.status == CodexApplyState::Applied
                }) && codex_login_detected(find_codex().as_deref()))
            {
                bail!("an API key is required until Codex login has been verified")
            }
        }
        CodexAuthMethod::Chatgpt => {
            if let Some(mut key) = input.api_key.take() {
                key.zeroize();
            }
            api_key_staged = previous_key_staged;
        }
    }

    let mut intent = CodexIntent {
        schema: INTENT_SCHEMA,
        auth_method: input.auth_method,
        model,
        base_url,
        permissions: input.permissions,
        status: CodexApplyState::PendingApply,
        api_key_staged,
        detail: "Codex settings are waiting to be applied".into(),
        updated_at: unix_time()?,
    };
    if let Err(error) = save_intent(&intent) {
        if api_key_staged {
            clear_secret_best_effort(CODEX_SECRET_PROVIDER);
        }
        return Err(error);
    }

    match apply_intent(&mut intent) {
        Ok(()) => status_from_intent(intent),
        Err(error) => {
            intent.status = CodexApplyState::Error;
            intent.detail = error.to_string().chars().take(300).collect();
            intent.updated_at = unix_time()?;
            let _ = save_intent(&intent);
            Err(error)
        }
    }
}

pub fn apply_pending_codex() -> Result<CodexConfigurationStatus> {
    let Some(mut intent) = load_intent()? else {
        return configuration_status();
    };
    match apply_intent(&mut intent) {
        Ok(()) => status_from_intent(intent),
        Err(error) => {
            intent.status = CodexApplyState::Error;
            intent.detail = error.to_string().chars().take(300).collect();
            intent.updated_at = unix_time()?;
            let _ = save_intent(&intent);
            Err(error)
        }
    }
}

pub fn configuration_status() -> Result<CodexConfigurationStatus> {
    let codex = find_codex();
    let installed = codex.is_some();
    let login_detected = codex_login_detected(codex.as_deref());
    let Some(intent) = load_intent()? else {
        return Ok(CodexConfigurationStatus {
            schema: INTENT_SCHEMA,
            status: CodexApplyState::NotConfigured,
            auth_method: None,
            model: None,
            base_url: None,
            permissions: None,
            codex_installed: installed,
            login_detected,
            api_key_staged: false,
            detail: "No Codex configuration has been saved in Air".into(),
            updated_at: None,
        });
    };
    status_from_observed(intent, installed, login_detected)
}

fn apply_intent(intent: &mut CodexIntent) -> Result<()> {
    merge_codex_config(intent)?;
    let Some(codex) = find_codex() else {
        intent.status = CodexApplyState::PendingInstall;
        intent.detail = "Settings are saved and will be applied after Codex is installed".into();
        intent.updated_at = unix_time()?;
        return save_intent(intent);
    };

    match intent.auth_method {
        CodexAuthMethod::ApiKey => {
            if intent.api_key_staged {
                let secret = lookup_secret(CODEX_SECRET_PROVIDER)?
                    .context("the staged Codex API key is unavailable in GNOME Keyring")?;
                codex_login_with_api_key(&codex, &secret)?;
                if !codex_login_detected(Some(&codex)) {
                    bail!("Codex did not verify the API key login")
                }
                clear_secret(CODEX_SECRET_PROVIDER, "staged Codex API key")?;
                intent.api_key_staged = false;
            } else if !codex_login_detected(Some(&codex)) {
                bail!("Codex login is missing and no API key is staged")
            }
            intent.status = CodexApplyState::Applied;
            intent.detail = "Codex settings and API key login were verified".into();
        }
        CodexAuthMethod::Chatgpt => {
            if intent.api_key_staged {
                clear_secret(CODEX_SECRET_PROVIDER, "staged Codex API key")?;
            } else {
                clear_secret_best_effort(CODEX_SECRET_PROVIDER);
            }
            intent.api_key_staged = false;
            if codex_login_detected(Some(&codex)) {
                intent.status = CodexApplyState::Applied;
                intent.detail = "Codex settings and ChatGPT login were verified".into();
            } else {
                intent.status = CodexApplyState::AwaitingLogin;
                intent.detail =
                    "Codex settings are applied; interactive ChatGPT login is still required"
                        .into();
            }
        }
    }
    intent.updated_at = unix_time()?;
    save_intent(intent)
}

fn status_from_intent(intent: CodexIntent) -> Result<CodexConfigurationStatus> {
    let codex = find_codex();
    let installed = codex.is_some();
    let login_detected = codex_login_detected(codex.as_deref());
    status_from_observed(intent, installed, login_detected)
}

fn status_from_observed(
    intent: CodexIntent,
    installed: bool,
    login_detected: bool,
) -> Result<CodexConfigurationStatus> {
    let status = if !installed {
        CodexApplyState::PendingInstall
    } else if intent.status == CodexApplyState::Applied && !login_detected {
        match intent.auth_method {
            CodexAuthMethod::Chatgpt => CodexApplyState::AwaitingLogin,
            CodexAuthMethod::ApiKey => CodexApplyState::Error,
        }
    } else {
        intent.status
    };
    Ok(CodexConfigurationStatus {
        schema: INTENT_SCHEMA,
        status,
        auth_method: Some(intent.auth_method),
        model: intent.model,
        base_url: intent.base_url,
        permissions: Some(intent.permissions),
        codex_installed: installed,
        login_detected,
        api_key_staged: intent.api_key_staged,
        detail: intent.detail,
        updated_at: Some(intent.updated_at),
    })
}

pub fn configure_claude(mut input: ConfigureClaudeInput) -> Result<ClaudeConfigurationStatus> {
    let previous = load_claude_intent()?;
    let model = validate_provider_optional_text(input.model.take(), "Claude Code", "model", 128)?;
    let base_url = validate_provider_base_url(input.base_url.take(), "Claude Code")?;
    let previous_key_stored = previous
        .as_ref()
        .is_some_and(|intent| intent.api_key_stored);
    let mut api_key_stored = previous_key_stored;

    match input.auth_method {
        ClaudeAuthMethod::ApiKey => {
            if let Some(mut key) = input.api_key.take().filter(|key| !key.is_empty()) {
                if let Err(error) = validate_provider_api_key(&key, "Claude Code") {
                    key.zeroize();
                    return Err(error);
                }
                let stored = store_secret(
                    CLAUDE_SECRET_PROVIDER,
                    "Infinimesh Air Claude API key",
                    key.as_bytes(),
                );
                key.zeroize();
                stored?;
                api_key_stored = true;
            } else if !api_key_stored {
                bail!("an API key is required until Claude Code has a stored credential")
            }
        }
        ClaudeAuthMethod::ClaudeAccount => {
            if let Some(mut key) = input.api_key.take() {
                key.zeroize();
            }
        }
    }

    let mut intent = ClaudeIntent {
        schema: INTENT_SCHEMA,
        auth_method: input.auth_method,
        model,
        base_url,
        permissions: input.permissions,
        status: CodexApplyState::PendingApply,
        api_key_stored,
        detail: "Claude Code settings are waiting to be applied".into(),
        updated_at: unix_time()?,
    };
    if let Err(error) = save_claude_intent(&intent) {
        if input.auth_method == ClaudeAuthMethod::ApiKey && api_key_stored {
            clear_secret_best_effort(CLAUDE_SECRET_PROVIDER);
        }
        return Err(error);
    }

    match apply_claude_intent(&mut intent) {
        Ok(()) => claude_status_from_intent(intent),
        Err(error) => {
            intent.status = CodexApplyState::Error;
            intent.detail = error.to_string().chars().take(300).collect();
            intent.updated_at = unix_time()?;
            let _ = save_claude_intent(&intent);
            Err(error)
        }
    }
}

pub fn apply_pending_claude() -> Result<ClaudeConfigurationStatus> {
    let Some(mut intent) = load_claude_intent()? else {
        return claude_configuration_status();
    };
    match apply_claude_intent(&mut intent) {
        Ok(()) => claude_status_from_intent(intent),
        Err(error) => {
            intent.status = CodexApplyState::Error;
            intent.detail = error.to_string().chars().take(300).collect();
            intent.updated_at = unix_time()?;
            let _ = save_claude_intent(&intent);
            Err(error)
        }
    }
}

pub fn apply_pending_configurations() -> Result<PendingProviderConfigurations> {
    let (codex, claude) = attempt_both(apply_pending_codex, apply_pending_claude);
    match (codex, claude) {
        (Ok(codex), Ok(claude)) => Ok(PendingProviderConfigurations {
            schema: INTENT_SCHEMA,
            codex,
            claude,
        }),
        (Err(codex), Err(claude)) => {
            bail!("Codex configuration failed: {codex}; Claude Code configuration failed: {claude}")
        }
        (Err(error), Ok(_)) => bail!("Codex configuration failed: {error}"),
        (Ok(_), Err(error)) => bail!("Claude Code configuration failed: {error}"),
    }
}

fn attempt_both<A, B>(
    first: impl FnOnce() -> Result<A>,
    second: impl FnOnce() -> Result<B>,
) -> (Result<A>, Result<B>) {
    let first_result = first();
    let second_result = second();
    (first_result, second_result)
}

pub fn claude_configuration_status() -> Result<ClaudeConfigurationStatus> {
    let claude = find_claude();
    let installed = claude.is_some();
    let Some(intent) = load_claude_intent()? else {
        return Ok(ClaudeConfigurationStatus {
            schema: INTENT_SCHEMA,
            status: CodexApplyState::NotConfigured,
            auth_method: None,
            model: None,
            base_url: None,
            permissions: None,
            claude_installed: installed,
            login_detected: claude_account_login_detected(claude.as_deref()),
            api_key_stored: false,
            detail: "No Claude Code configuration has been saved in Air".into(),
            updated_at: None,
        });
    };
    claude_status_from_observed(intent, claude.as_deref())
}

pub fn write_claude_api_key() -> Result<()> {
    let secret = lookup_secret(CLAUDE_SECRET_PROVIDER)?
        .context("the Claude API key is unavailable in GNOME Keyring")?;
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    output.write_all(secret.as_bytes())?;
    output.write_all(b"\n")?;
    output.flush().context("cannot return the Claude API key")
}

fn apply_claude_intent(intent: &mut ClaudeIntent) -> Result<()> {
    if intent.auth_method == ClaudeAuthMethod::ClaudeAccount && intent.api_key_stored {
        clear_secret(CLAUDE_SECRET_PROVIDER, "Claude API key")?;
        intent.api_key_stored = false;
    }
    merge_claude_settings(intent)?;
    let Some(claude) = find_claude() else {
        intent.status = CodexApplyState::PendingInstall;
        intent.detail =
            "Settings are saved and will be applied after Claude Code is installed".into();
        intent.updated_at = unix_time()?;
        return save_claude_intent(intent);
    };

    match intent.auth_method {
        ClaudeAuthMethod::ApiKey => {
            if lookup_secret(CLAUDE_SECRET_PROVIDER)?.is_none() {
                intent.api_key_stored = false;
                bail!("Claude Code API key is missing from GNOME Keyring")
            }
            intent.api_key_stored = true;
            intent.status = CodexApplyState::Applied;
            intent.detail =
                "Claude Code settings and GNOME Keyring credential helper are configured".into();
        }
        ClaudeAuthMethod::ClaudeAccount => {
            if claude_account_login_detected(Some(&claude)) {
                intent.status = CodexApplyState::Applied;
                intent.detail = "Claude Code settings and account login were verified".into();
            } else {
                intent.status = CodexApplyState::AwaitingLogin;
                intent.detail =
                    "Claude Code settings are applied; interactive account login is still required"
                        .into();
            }
        }
    }
    intent.updated_at = unix_time()?;
    save_claude_intent(intent)
}

fn claude_status_from_intent(intent: ClaudeIntent) -> Result<ClaudeConfigurationStatus> {
    let claude = find_claude();
    claude_status_from_observed(intent, claude.as_deref())
}

fn claude_status_from_observed(
    intent: ClaudeIntent,
    claude: Option<&Path>,
) -> Result<ClaudeConfigurationStatus> {
    let installed = claude.is_some();
    let (login_detected, api_key_stored) = match intent.auth_method {
        ClaudeAuthMethod::ApiKey => {
            let stored = lookup_secret(CLAUDE_SECRET_PROVIDER)?.is_some();
            (stored, stored)
        }
        ClaudeAuthMethod::ClaudeAccount => (claude_account_login_detected(claude), false),
    };
    let status = if !installed {
        CodexApplyState::PendingInstall
    } else if intent.status == CodexApplyState::Applied && !login_detected {
        match intent.auth_method {
            ClaudeAuthMethod::ClaudeAccount => CodexApplyState::AwaitingLogin,
            ClaudeAuthMethod::ApiKey => CodexApplyState::Error,
        }
    } else {
        intent.status
    };
    Ok(ClaudeConfigurationStatus {
        schema: INTENT_SCHEMA,
        status,
        auth_method: Some(intent.auth_method),
        model: intent.model,
        base_url: intent.base_url,
        permissions: Some(intent.permissions),
        claude_installed: installed,
        login_detected,
        api_key_stored,
        detail: intent.detail,
        updated_at: Some(intent.updated_at),
    })
}

fn validate_optional_text(
    value: Option<String>,
    label: &str,
    maximum: usize,
) -> Result<Option<String>> {
    let value = value.map(|value| value.trim().to_owned());
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > maximum || value.chars().any(char::is_control) {
        bail!("Codex {label} must be at most {maximum} characters without control characters")
    }
    Ok(Some(value))
}

fn validate_base_url(value: Option<String>) -> Result<Option<String>> {
    let Some(value) = validate_optional_text(value, "base URL", 512)? else {
        return Ok(None);
    };
    let parsed = Url::parse(&value).map_err(|_| anyhow!("Codex base URL is invalid"))?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!("Codex base URL must be an HTTPS URL without credentials, query, or fragment")
    }
    let normalized = parsed.to_string();
    Ok(Some(normalized.trim_end_matches('/').to_owned()))
}

fn validate_api_key(key: &str) -> Result<()> {
    if key.len() < 8
        || key.len() > 4096
        || key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        bail!("Codex API key must be 8-4096 characters without whitespace")
    }
    Ok(())
}

fn validate_provider_optional_text(
    value: Option<String>,
    provider: &str,
    label: &str,
    maximum: usize,
) -> Result<Option<String>> {
    let value = value.map(|value| value.trim().to_owned());
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > maximum || value.chars().any(char::is_control) {
        bail!("{provider} {label} must be at most {maximum} characters without control characters")
    }
    Ok(Some(value))
}

fn validate_provider_base_url(value: Option<String>, provider: &str) -> Result<Option<String>> {
    let Some(value) = validate_provider_optional_text(value, provider, "base URL", 512)? else {
        return Ok(None);
    };
    let parsed = Url::parse(&value).map_err(|_| anyhow!("{provider} base URL is invalid"))?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!("{provider} base URL must be an HTTPS URL without credentials, query, or fragment")
    }
    let normalized = parsed.to_string();
    Ok(Some(normalized.trim_end_matches('/').to_owned()))
}

fn validate_provider_api_key(key: &str, provider: &str) -> Result<()> {
    if key.len() < 8
        || key.len() > 4096
        || key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        bail!("{provider} API key must be 8-4096 characters without whitespace")
    }
    Ok(())
}

fn merge_codex_config(intent: &CodexIntent) -> Result<()> {
    let path = codex_config_path()?;
    prepare_private_config_path(&path, "Codex")?;
    let mut document = if path.exists() {
        let metadata = fs::metadata(&path)?;
        if metadata.len() > MAX_CONFIG_BYTES {
            bail!("existing Codex config exceeds the 1 MiB safety limit")
        }
        fs::read_to_string(&path)
            .context("cannot read the existing Codex config")?
            .parse::<DocumentMut>()
            .map_err(|_| anyhow!("existing Codex config is not valid TOML"))?
    } else {
        DocumentMut::new()
    };

    apply_managed_fields(&mut document, intent)?;

    write_private_atomic(&path, document.to_string().as_bytes())
        .context("cannot atomically write the Codex config")
}

fn apply_managed_fields(document: &mut DocumentMut, intent: &CodexIntent) -> Result<()> {
    if let Some(model) = &intent.model {
        document["model"] = value(model);
    } else {
        document.as_table_mut().remove("model");
    }
    document["approval_policy"] = value("on-request");
    document["sandbox_mode"] = value(match intent.permissions {
        CodexPermissions::ReadOnly => "read-only",
        CodexPermissions::WorkspaceWrite => "workspace-write",
    });
    document["cli_auth_credentials_store"] = value("keyring");
    document["check_for_update_on_startup"] = value(false);

    if let Some(base_url) = &intent.base_url {
        document["model_provider"] = value(AIR_CODEX_PROVIDER);
        let providers = document
            .as_table_mut()
            .entry("model_providers")
            .or_insert(Item::Table(Table::new()))
            .as_table_mut()
            .context("existing Codex model_providers setting must be a table")?;
        let provider = providers
            .entry(AIR_CODEX_PROVIDER)
            .or_insert(Item::Table(Table::new()));
        if !provider.is_table() {
            *provider = Item::Table(Table::new());
        }
        let provider = provider
            .as_table_mut()
            .context("managed Codex Provider setting must be a table")?;
        provider["name"] = value("Infinimesh OpenAI endpoint");
        provider["base_url"] = value(base_url);
        provider["wire_api"] = value("responses");
        provider["requires_openai_auth"] = value(true);
    } else {
        let managed_provider_selected = document
            .get("model_provider")
            .and_then(Item::as_str)
            .is_some_and(|provider| provider == AIR_CODEX_PROVIDER);
        if managed_provider_selected {
            document.as_table_mut().remove("model_provider");
        }
        if let Some(providers) = document
            .get_mut("model_providers")
            .and_then(Item::as_table_mut)
        {
            providers.remove(AIR_CODEX_PROVIDER);
            if providers.is_empty() {
                document.as_table_mut().remove("model_providers");
            }
        }
    }
    Ok(())
}

fn merge_claude_settings(intent: &ClaudeIntent) -> Result<()> {
    let path = claude_settings_path()?;
    prepare_private_config_path(&path, "Claude Code")?;
    let mut settings = if path.exists() {
        let metadata = fs::metadata(&path)?;
        if metadata.len() > MAX_CONFIG_BYTES {
            bail!("existing Claude Code settings exceed the 1 MiB safety limit")
        }
        serde_json::from_slice::<JsonValue>(&fs::read(&path)?)
            .map_err(|_| anyhow!("existing Claude Code settings are not valid JSON"))?
    } else {
        JsonValue::Object(JsonMap::new())
    };

    apply_claude_managed_fields(&mut settings, intent)?;
    let mut bytes = serde_json::to_vec_pretty(&settings)?;
    bytes.push(b'\n');
    write_private_atomic(&path, &bytes).context("cannot atomically write Claude Code settings")
}

fn apply_claude_managed_fields(settings: &mut JsonValue, intent: &ClaudeIntent) -> Result<()> {
    let root = settings
        .as_object_mut()
        .context("existing Claude Code settings must be a JSON object")?;

    match &intent.model {
        Some(model) => {
            root.insert("model".into(), JsonValue::String(model.clone()));
        }
        None => {
            root.remove("model");
        }
    }

    match intent.auth_method {
        ClaudeAuthMethod::ApiKey => {
            root.insert(
                "apiKeyHelper".into(),
                JsonValue::String(CLAUDE_API_KEY_HELPER.into()),
            );
        }
        ClaudeAuthMethod::ClaudeAccount => {
            root.remove("apiKeyHelper");
        }
    }

    if let Some(base_url) = &intent.base_url {
        let environment = root
            .entry("env")
            .or_insert_with(|| JsonValue::Object(JsonMap::new()))
            .as_object_mut()
            .context("existing Claude Code env setting must be a JSON object")?;
        environment.insert(
            "ANTHROPIC_BASE_URL".into(),
            JsonValue::String(base_url.clone()),
        );
    } else if let Some(environment) = root.get_mut("env").and_then(JsonValue::as_object_mut) {
        environment.remove("ANTHROPIC_BASE_URL");
        if environment.is_empty() {
            root.remove("env");
        }
    }

    let permissions = root
        .entry("permissions")
        .or_insert_with(|| JsonValue::Object(JsonMap::new()))
        .as_object_mut()
        .context("existing Claude Code permissions setting must be a JSON object")?;
    permissions.insert(
        "defaultMode".into(),
        JsonValue::String(
            match intent.permissions {
                ClaudePermissions::ReadOnly => "plan",
                ClaudePermissions::WorkspaceWrite => "acceptEdits",
            }
            .into(),
        ),
    );
    Ok(())
}

fn prepare_private_config_path(path: &Path, provider: &str) -> Result<()> {
    let directory = path
        .parent()
        .with_context(|| format!("{provider} config path has no parent"))?;
    match fs::symlink_metadata(directory) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                bail!("the {provider} config directory must be a real directory")
            }
            ensure_current_owner(&metadata, &format!("{provider} config directory"))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(directory)
                .with_context(|| format!("cannot create the {provider} config directory"))?;
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("cannot inspect the {provider} config directory"));
        }
    }
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                bail!("the {provider} config path must be a regular file")
            }
            ensure_current_owner(&metadata, &format!("{provider} config"))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("cannot inspect the {provider} config"));
        }
    }
    Ok(())
}

fn ensure_current_owner(metadata: &fs::Metadata, label: &str) -> Result<()> {
    let uid = current_uid().context("cannot determine the current user UID")?;
    if metadata.uid() != uid {
        bail!("{label} must be owned by the current user")
    }
    Ok(())
}

fn current_uid() -> Option<u32> {
    let output = Command::new("/usr/bin/id").arg("-u").output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().parse().ok())
        .flatten()
}

fn intent_path() -> Result<PathBuf> {
    Ok(config_directory()?.join("provider-intents/codex.json"))
}

fn codex_config_path() -> Result<PathBuf> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")?;
    Ok(home.join(".codex/config.toml"))
}

fn claude_intent_path() -> Result<PathBuf> {
    Ok(config_directory()?.join("provider-intents/claude.json"))
}

fn claude_settings_path() -> Result<PathBuf> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")?;
    Ok(home.join(".claude/settings.json"))
}

fn load_intent() -> Result<Option<CodexIntent>> {
    let path = intent_path()?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot read the Codex configuration intent"),
    };
    let intent: CodexIntent = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("saved Codex configuration intent is invalid"))?;
    if intent.schema != INTENT_SCHEMA {
        bail!("saved Codex configuration intent uses an unsupported schema")
    }
    Ok(Some(intent))
}

fn save_intent(intent: &CodexIntent) -> Result<()> {
    write_private_atomic(&intent_path()?, &serde_json::to_vec_pretty(intent)?)
        .context("cannot save the Codex configuration intent")
}

fn load_claude_intent() -> Result<Option<ClaudeIntent>> {
    let path = claude_intent_path()?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).context("cannot read the Claude Code configuration intent");
        }
    };
    let intent: ClaudeIntent = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("saved Claude Code configuration intent is invalid"))?;
    if intent.schema != INTENT_SCHEMA {
        bail!("saved Claude Code configuration intent uses an unsupported schema")
    }
    Ok(Some(intent))
}

fn save_claude_intent(intent: &ClaudeIntent) -> Result<()> {
    write_private_atomic(&claude_intent_path()?, &serde_json::to_vec_pretty(intent)?)
        .context("cannot save the Claude Code configuration intent")
}

fn store_secret(provider: &str, label: &str, secret: &[u8]) -> Result<()> {
    let tool = find_command("secret-tool")
        .context("GNOME Keyring support is unavailable; install the libsecret-tools package")?;
    let mut child = Command::new(tool)
        .args([
            "store",
            &format!("--label={label}"),
            "service",
            SECRET_SERVICE,
            "provider",
            provider,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot access GNOME Keyring")?;
    let mut stdin = child
        .stdin
        .take()
        .context("GNOME Keyring stdin is unavailable")?;
    stdin.write_all(secret)?;
    stdin.write_all(b"\n")?;
    drop(stdin);
    if !wait_for_child(&mut child, Duration::from_secs(20))?.success() {
        bail!("GNOME Keyring rejected the {provider} API key")
    }
    Ok(())
}

struct Secret(Vec<u8>);

impl Secret {
    fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

fn lookup_secret(provider: &str) -> Result<Option<Secret>> {
    let tool = find_command("secret-tool").context("GNOME Keyring support is unavailable")?;
    let mut child = Command::new(tool)
        .args(["lookup", "service", SECRET_SERVICE, "provider", provider])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot query GNOME Keyring")?;
    let status = wait_for_child(&mut child, Duration::from_secs(20))?;
    if !status.success() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("GNOME Keyring output is unavailable")?
        .take(4097)
        .read_to_end(&mut bytes)?;
    while bytes
        .last()
        .is_some_and(|byte| matches!(byte, b'\n' | b'\r'))
    {
        bytes.pop();
    }
    if bytes.is_empty() || bytes.len() > 4096 {
        bytes.zeroize();
        bail!("GNOME Keyring returned an invalid {provider} credential")
    }
    Ok(Some(Secret(bytes)))
}

fn clear_secret(provider: &str, label: &str) -> Result<()> {
    let tool = find_command("secret-tool").context("GNOME Keyring support is unavailable")?;
    let status = Command::new(tool)
        .args(["clear", "service", SECRET_SERVICE, "provider", provider])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| format!("cannot remove the {label} from GNOME Keyring"))?;
    if !status.success() {
        bail!("GNOME Keyring could not remove the {label}")
    }
    Ok(())
}

fn clear_secret_best_effort(provider: &str) {
    let _ = clear_secret(provider, "stored API key");
}

fn codex_login_with_api_key(codex: &Path, secret: &Secret) -> Result<()> {
    let mut child = Command::new(codex)
        .args(["login", "--with-api-key"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start Codex API key login")?;
    let mut stdin = child
        .stdin
        .take()
        .context("Codex login stdin is unavailable")?;
    stdin.write_all(secret.as_bytes())?;
    stdin.write_all(b"\n")?;
    drop(stdin);
    if !wait_for_child(&mut child, Duration::from_secs(120))?.success() {
        bail!("Codex rejected the API key login")
    }
    Ok(())
}

fn codex_login_detected(codex: Option<&Path>) -> bool {
    let Some(codex) = codex else {
        return false;
    };
    let Ok(mut child) = Command::new(codex)
        .args(["login", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    wait_for_child(&mut child, Duration::from_secs(10)).is_ok_and(|status| status.success())
}

fn claude_account_login_detected(claude: Option<&Path>) -> bool {
    let Some(claude) = claude else {
        return false;
    };
    let Ok(mut child) = Command::new(claude)
        .args(["auth", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    wait_for_child(&mut child, Duration::from_secs(10)).is_ok_and(|status| status.success())
}

fn find_codex() -> Option<PathBuf> {
    find_command("codex")
}

fn find_claude() -> Option<PathBuf> {
    find_command("claude")
}

fn find_command(name: &str) -> Option<PathBuf> {
    env::var_os("PATH")
        .into_iter()
        .flat_map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .map(|directory| directory.join(name))
        .chain([
            PathBuf::from("/usr/bin").join(name),
            PathBuf::from("/usr/local/bin").join(name),
        ])
        .find(|path| path.is_file())
}

fn wait_for_child(child: &mut Child, timeout: Duration) -> Result<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            child.kill()?;
            let _ = child.wait();
            bail!("local credential operation timed out")
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn unix_time() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::fs::symlink;

    fn intent(base_url: Option<&str>, permissions: CodexPermissions) -> CodexIntent {
        CodexIntent {
            schema: 1,
            auth_method: CodexAuthMethod::ApiKey,
            model: Some("test-model".into()),
            base_url: base_url.map(ToOwned::to_owned),
            permissions,
            status: CodexApplyState::PendingApply,
            api_key_staged: true,
            detail: String::new(),
            updated_at: 1,
        }
    }

    fn merge_document(existing: &str, intent: &CodexIntent) -> DocumentMut {
        let mut document = existing.parse::<DocumentMut>().unwrap();
        apply_managed_fields(&mut document, intent).unwrap();
        document
    }

    fn claude_intent(
        auth_method: ClaudeAuthMethod,
        base_url: Option<&str>,
        permissions: ClaudePermissions,
    ) -> ClaudeIntent {
        ClaudeIntent {
            schema: 1,
            auth_method,
            model: Some("claude-test-model".into()),
            base_url: base_url.map(ToOwned::to_owned),
            permissions,
            status: CodexApplyState::PendingApply,
            api_key_stored: auth_method == ClaudeAuthMethod::ApiKey,
            detail: String::new(),
            updated_at: 1,
        }
    }

    #[test]
    fn managed_codex_fields_preserve_unrelated_toml() {
        let document = merge_document(
            "# user setting\n[features]\nmulti_agent = true\n",
            &intent(
                Some("https://gateway.example.com/v1"),
                CodexPermissions::WorkspaceWrite,
            ),
        );
        assert_eq!(document["features"]["multi_agent"].as_bool(), Some(true));
        assert_eq!(document["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(
            document["cli_auth_credentials_store"].as_str(),
            Some("keyring")
        );
        assert_eq!(
            document["model_providers"][AIR_CODEX_PROVIDER]["base_url"].as_str(),
            Some("https://gateway.example.com/v1")
        );
        assert!(document.to_string().contains("# user setting"));
    }

    #[test]
    fn clearing_the_managed_model_restores_the_codex_default() {
        let mut desired = intent(None, CodexPermissions::ReadOnly);
        desired.model = None;
        let document = merge_document("model = \"old-model\"\ncustom = true\n", &desired);
        assert!(document.get("model").is_none());
        assert_eq!(document["custom"].as_bool(), Some(true));
    }

    #[test]
    fn incompatible_provider_table_fails_without_overwriting_user_data() {
        let mut document = "model_providers = \"user-value\"\n"
            .parse::<DocumentMut>()
            .unwrap();
        let result = apply_managed_fields(
            &mut document,
            &intent(
                Some("https://api.example.com/v1"),
                CodexPermissions::ReadOnly,
            ),
        );
        assert!(result.is_err());
        assert_eq!(document["model_providers"].as_str(), Some("user-value"));
    }

    #[test]
    fn base_url_requires_https_without_embedded_credentials() {
        assert_eq!(
            validate_base_url(Some("https://api.example.com/v1/".into())).unwrap(),
            Some("https://api.example.com/v1".into())
        );
        assert!(validate_base_url(Some("http://api.example.com/v1".into())).is_err());
        assert!(validate_base_url(Some("https://user:secret@example.com/v1".into())).is_err());
    }

    #[test]
    fn api_keys_reject_whitespace_and_are_never_part_of_the_intent() {
        assert!(validate_api_key("sk-example_123456").is_ok());
        assert!(validate_api_key("sk-example key").is_err());
        let json = serde_json::to_string(&intent(None, CodexPermissions::ReadOnly)).unwrap();
        assert!(!json.contains("sk-"));
    }

    #[test]
    fn managed_claude_fields_preserve_unrelated_json() {
        let mut settings = serde_json::json!({
            "theme": "dark",
            "env": { "USER_VALUE": "preserve" },
            "permissions": { "allow": ["Read"] }
        });
        let intent = claude_intent(
            ClaudeAuthMethod::ApiKey,
            Some("https://gateway.example.com/anthropic"),
            ClaudePermissions::WorkspaceWrite,
        );
        apply_claude_managed_fields(&mut settings, &intent).unwrap();

        assert_eq!(settings["theme"], "dark");
        assert_eq!(settings["env"]["USER_VALUE"], "preserve");
        assert_eq!(
            settings["env"]["ANTHROPIC_BASE_URL"],
            "https://gateway.example.com/anthropic"
        );
        assert_eq!(settings["permissions"]["allow"][0], "Read");
        assert_eq!(settings["permissions"]["defaultMode"], "acceptEdits");
        assert_eq!(settings["apiKeyHelper"], CLAUDE_API_KEY_HELPER);
    }

    #[test]
    fn claude_credentials_never_appear_in_intent_or_settings() {
        let intent = claude_intent(ClaudeAuthMethod::ApiKey, None, ClaudePermissions::ReadOnly);
        let mut settings = serde_json::json!({});
        apply_claude_managed_fields(&mut settings, &intent).unwrap();

        assert!(!serde_json::to_string(&intent).unwrap().contains("sk-ant-"));
        assert!(!settings.to_string().contains("sk-ant-"));
        assert_eq!(settings["permissions"]["defaultMode"], "plan");
        assert_eq!(settings["apiKeyHelper"], CLAUDE_API_KEY_HELPER);
    }

    #[test]
    fn clearing_claude_optional_fields_only_removes_managed_values() {
        let mut settings = serde_json::json!({
            "model": "old-model",
            "apiKeyHelper": CLAUDE_API_KEY_HELPER,
            "env": {
                "ANTHROPIC_BASE_URL": "https://old.example.com",
                "USER_VALUE": "preserve"
            },
            "permissions": { "allow": ["Read"] },
            "theme": "dark"
        });
        let mut intent = claude_intent(
            ClaudeAuthMethod::ClaudeAccount,
            None,
            ClaudePermissions::ReadOnly,
        );
        intent.model = None;
        apply_claude_managed_fields(&mut settings, &intent).unwrap();

        assert!(settings.get("model").is_none());
        assert!(settings.get("apiKeyHelper").is_none());
        assert!(settings["env"].get("ANTHROPIC_BASE_URL").is_none());
        assert_eq!(settings["env"]["USER_VALUE"], "preserve");
        assert_eq!(settings["permissions"]["allow"][0], "Read");
        assert_eq!(settings["theme"], "dark");
    }

    #[test]
    fn incompatible_claude_settings_fail_without_replacing_user_data() {
        let mut settings = serde_json::json!({ "permissions": "user-value" });
        let original = settings.clone();
        let result = apply_claude_managed_fields(
            &mut settings,
            &claude_intent(
                ClaudeAuthMethod::ClaudeAccount,
                None,
                ClaudePermissions::ReadOnly,
            ),
        );
        assert!(result.is_err());
        assert_eq!(settings["permissions"], original["permissions"]);
    }

    #[test]
    fn symlinked_provider_config_directory_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        fs::create_dir(&target).unwrap();
        let linked = root.path().join("linked");
        symlink(&target, &linked).unwrap();

        let result = prepare_private_config_path(&linked.join("settings.json"), "Claude Code");
        assert!(result.is_err());
        assert!(!target.join("settings.json").exists());
    }

    #[test]
    fn pending_provider_application_attempts_both_tools_after_an_error() {
        let attempts = Cell::new(0);
        let (codex, claude) = attempt_both(
            || {
                attempts.set(attempts.get() + 1);
                Err::<(), _>(anyhow!("Codex failed"))
            },
            || {
                attempts.set(attempts.get() + 1);
                Ok(())
            },
        );
        assert!(codex.is_err());
        assert!(claude.is_ok());
        assert_eq!(attempts.get(), 2);
    }
}
