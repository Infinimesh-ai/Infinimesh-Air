use air_core::{CheckLevel, PreflightReport};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::LazyLock};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DoctorLevel {
    Pass,
    Warn,
    Fail,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorCheck {
    pub code: String,
    pub level: DoctorLevel,
    pub summary: String,
    pub remediation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorReport {
    pub schema: u32,
    pub generated_at: DateTime<Utc>,
    pub target: String,
    pub install_ready: bool,
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn from_preflight(report: &PreflightReport) -> Self {
        Self {
            schema: 1,
            generated_at: Utc::now(),
            target: "ubuntu-26.04-amd64".to_owned(),
            install_ready: report.can_install(),
            checks: report
                .findings
                .iter()
                .map(|finding| DoctorCheck {
                    code: format!("preflight.{:?}", finding.code).to_ascii_lowercase(),
                    level: match finding.level {
                        CheckLevel::Pass => DoctorLevel::Pass,
                        CheckLevel::Warn => DoctorLevel::Warn,
                        CheckLevel::Block => DoctorLevel::Fail,
                    },
                    summary: format!("{} ({})", finding.message, finding.observed),
                    remediation: (finding.level != CheckLevel::Pass)
                        .then(|| finding.message.clone()),
                })
                .collect(),
        }
    }

    pub fn extend(&mut self, checks: impl IntoIterator<Item = DoctorCheck>) {
        self.checks.extend(checks);
        self.install_ready = !self
            .checks
            .iter()
            .any(|check| check.level == DoctorLevel::Fail);
    }

    pub fn redacted_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self).map(|json| redact(&json))
    }
}

static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----")
        .expect("valid private-key regex")
});
static AUTHORIZATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(authorization\s*:\s*(?:bearer|basic)\s+)[^\s\r\n]+")
        .expect("valid authorization regex")
});
static COOKIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(cookie\s*:\s*)[^\r\n]+").expect("valid cookie regex"));
static NAMED_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(api[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret|password)\s*[:=]\s*[\"']?[^\s\"',}\]]+"#,
    )
    .expect("valid named-secret regex")
});
static TOKEN_SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{12,}|eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,})\b",
    )
        .expect("valid token-shape regex")
});
static URL_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([?&](?:api[_-]?key|token|access_token|code|sig|signature)=)[^&\s]+")
        .expect("valid URL-secret regex")
});

pub fn redact(input: &str) -> String {
    let value = PRIVATE_KEY.replace_all(input, "[REDACTED PRIVATE KEY]");
    let value = AUTHORIZATION.replace_all(&value, "$1[REDACTED]");
    let value = COOKIE.replace_all(&value, "$1[REDACTED]");
    let value = NAMED_SECRET.replace_all(&value, "$1=[REDACTED]");
    let value = URL_SECRET.replace_all(&value, "$1[REDACTED]");
    TOKEN_SHAPE
        .replace_all(&value, "[REDACTED TOKEN]")
        .into_owned()
}

pub struct BundlePolicy;

impl BundlePolicy {
    pub fn path_allowed(path: &Path) -> bool {
        let normalized = path.to_string_lossy().to_ascii_lowercase();
        let denied = [
            "/.cc-switch/",
            "/.ssh/",
            "/.codex/",
            "/.claude/",
            "/workspaces/",
            "/rime/userdb",
            ".ovpn",
            "identity.key",
            "credential",
            "cookie",
            "subscription",
        ];
        if denied.iter().any(|fragment| normalized.contains(fragment)) {
            return false;
        }

        normalized.contains("/var/log/infinimesh-air/")
            || normalized.contains("/.local/share/infinimesh-air/diagnostics/")
            || normalized.ends_with("install-state.json")
            || normalized.ends_with("network-policy-state.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_common_tokens_headers_and_private_keys() {
        let input = concat!(
            "Authorization: Bearer abc.def.secret\n",
            "Cookie: session=topsecret\n",
            "api_key=sk-1234567890abcdef\n",
            "https://example.test/callback?code=oauth-secret&state=public\n",
            "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----"
        );
        let output = redact(input);
        assert!(!output.contains("abc.def.secret"));
        assert!(!output.contains("topsecret"));
        assert!(!output.contains("sk-1234567890abcdef"));
        assert!(!output.contains("oauth-secret"));
        assert!(!output.contains("\nabc\n"));
    }

    #[test]
    fn diagnostic_bundle_denies_sensitive_product_paths() {
        assert!(!BundlePolicy::path_allowed(Path::new(
            "/home/user/.cc-switch/cc-switch.db"
        )));
        assert!(!BundlePolicy::path_allowed(Path::new(
            "/home/user/Infinimesh/Workspaces/app/file"
        )));
        assert!(!BundlePolicy::path_allowed(Path::new(
            "/var/lib/infinimesh-air/device/identity.key"
        )));
        assert!(BundlePolicy::path_allowed(Path::new(
            "/var/log/infinimesh-air/air-sysd.log"
        )));
    }
}
