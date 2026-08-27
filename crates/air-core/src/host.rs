use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

pub const TARGET_OS_ID: &str = "ubuntu";
pub const TARGET_VERSION_ID: &str = "26.04";
pub const TARGET_ARCHITECTURE: &str = "amd64";
const MIN_ROOT_BYTES: u64 = 15 * 1024 * 1024 * 1024;
const RECOMMENDED_MEMORY_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const EARLIEST_REASONABLE_TIME: i64 = 1_735_689_600; // 2025-01-01T00:00:00Z

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostFacts {
    pub os_id: String,
    pub version_id: String,
    pub architecture: String,
    pub desktop: Option<String>,
    pub session_type: Option<String>,
    pub systemd_user_session: bool,
    pub root_available_bytes: u64,
    pub memory_bytes: u64,
    pub unix_time: i64,
    pub secure_boot_enabled: Option<bool>,
    pub existing_components: Vec<String>,
}

impl HostFacts {
    pub fn probe() -> Self {
        let os_release = read_os_release(Path::new("/etc/os-release"));
        let architecture = command_output("dpkg", &["--print-architecture"])
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| env::consts::ARCH.to_owned());

        Self {
            os_id: os_release
                .get("ID")
                .cloned()
                .unwrap_or_else(|| env::consts::OS.to_owned()),
            version_id: os_release.get("VERSION_ID").cloned().unwrap_or_default(),
            architecture,
            desktop: env::var("XDG_CURRENT_DESKTOP").ok(),
            session_type: env::var("XDG_SESSION_TYPE").ok(),
            systemd_user_session: env::var("XDG_RUNTIME_DIR")
                .ok()
                .map(|path| Path::new(&path).join("systemd/private").exists())
                .unwrap_or(false),
            root_available_bytes: root_available_bytes(),
            memory_bytes: memory_bytes(),
            unix_time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or_default(),
            secure_boot_enabled: secure_boot_enabled(),
            existing_components: ["ibus", "rime_deployer", "v2raya", "rustdesk", "cc-switch"]
                .into_iter()
                .filter(|command| command_exists(command))
                .map(str::to_owned)
                .collect(),
        }
    }

    pub fn evaluate(&self) -> PreflightReport {
        let mut findings = Vec::new();
        blocking_equal(
            &mut findings,
            CheckCode::OperatingSystem,
            &self.os_id,
            TARGET_OS_ID,
            "Air only supports Ubuntu.",
        );
        blocking_equal(
            &mut findings,
            CheckCode::OperatingSystemVersion,
            &self.version_id,
            TARGET_VERSION_ID,
            "Air requires Ubuntu 26.04 LTS.",
        );
        blocking_equal(
            &mut findings,
            CheckCode::Architecture,
            &self.architecture,
            TARGET_ARCHITECTURE,
            "Air only supports the amd64/x86_64 build.",
        );

        let gnome = self
            .desktop
            .as_deref()
            .is_some_and(|desktop| desktop.to_ascii_lowercase().contains("gnome"));
        findings.push(finding(
            CheckCode::Desktop,
            if gnome {
                CheckLevel::Pass
            } else {
                CheckLevel::Block
            },
            self.desktop.as_deref().unwrap_or("not detected"),
            "A GNOME Desktop session is required.",
        ));
        findings.push(finding(
            CheckCode::SystemdUserSession,
            if self.systemd_user_session {
                CheckLevel::Pass
            } else {
                CheckLevel::Block
            },
            if self.systemd_user_session {
                "available"
            } else {
                "not detected"
            },
            "A systemd user session is required for air-agentd and Happy.",
        ));
        findings.push(finding(
            CheckCode::RootDisk,
            if self.root_available_bytes >= MIN_ROOT_BYTES {
                CheckLevel::Pass
            } else {
                CheckLevel::Block
            },
            &format_bytes(self.root_available_bytes),
            "At least 15 GiB must remain available on the root filesystem.",
        ));
        findings.push(finding(
            CheckCode::SystemTime,
            if self.unix_time >= EARLIEST_REASONABLE_TIME {
                CheckLevel::Pass
            } else {
                CheckLevel::Block
            },
            &Utc.timestamp_opt(self.unix_time, 0)
                .single()
                .map(|value| value.to_rfc3339())
                .unwrap_or_else(|| "invalid".to_owned()),
            "System time must be valid before TLS and signature verification.",
        ));
        findings.push(finding(
            CheckCode::Memory,
            if self.memory_bytes >= RECOMMENDED_MEMORY_BYTES {
                CheckLevel::Pass
            } else {
                CheckLevel::Warn
            },
            &format_bytes(self.memory_bytes),
            "Less than 8 GiB may reduce desktop and Agent reliability.",
        ));
        findings.push(finding(
            CheckCode::DisplaySession,
            if self.session_type.as_deref() == Some("wayland") {
                CheckLevel::Pass
            } else {
                CheckLevel::Warn
            },
            self.session_type.as_deref().unwrap_or("not detected"),
            "Wayland is the supported default; Air does not silently switch to X11.",
        ));

        if self.secure_boot_enabled == Some(true) {
            findings.push(finding(
                CheckCode::SecureBoot,
                CheckLevel::Warn,
                "enabled",
                "Secure Boot may affect third-party packages and kernel integrations.",
            ));
        }
        if !self.existing_components.is_empty() {
            findings.push(finding(
                CheckCode::ExistingComponents,
                CheckLevel::Warn,
                &self.existing_components.join(", "),
                "Existing components must be inspected before Air changes them.",
            ));
        }

        PreflightReport {
            facts: self.clone(),
            findings,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CheckCode {
    OperatingSystem,
    OperatingSystemVersion,
    Architecture,
    Desktop,
    SystemdUserSession,
    RootDisk,
    SystemTime,
    Memory,
    DisplaySession,
    SecureBoot,
    ExistingComponents,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckLevel {
    Pass,
    Warn,
    Block,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckFinding {
    pub code: CheckCode,
    pub level: CheckLevel,
    pub observed: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightReport {
    pub facts: HostFacts,
    pub findings: Vec<CheckFinding>,
}

impl PreflightReport {
    pub fn can_install(&self) -> bool {
        !self
            .findings
            .iter()
            .any(|finding| finding.level == CheckLevel::Block)
    }

    pub fn matches_target_platform(&self) -> bool {
        self.findings
            .iter()
            .filter(|finding| {
                matches!(
                    finding.code,
                    CheckCode::OperatingSystem
                        | CheckCode::OperatingSystemVersion
                        | CheckCode::Architecture
                )
            })
            .all(|finding| finding.level == CheckLevel::Pass)
    }

    pub fn blockers(&self) -> impl Iterator<Item = &CheckFinding> {
        self.findings
            .iter()
            .filter(|finding| finding.level == CheckLevel::Block)
    }
}

fn blocking_equal(
    findings: &mut Vec<CheckFinding>,
    code: CheckCode,
    observed: &str,
    expected: &str,
    message: &str,
) {
    let matches = observed.eq_ignore_ascii_case(expected)
        || (code == CheckCode::Architecture
            && expected == TARGET_ARCHITECTURE
            && observed.eq_ignore_ascii_case("x86_64"));
    findings.push(finding(
        code,
        if matches {
            CheckLevel::Pass
        } else {
            CheckLevel::Block
        },
        observed,
        message,
    ));
}

fn finding(code: CheckCode, level: CheckLevel, observed: &str, message: &str) -> CheckFinding {
    CheckFinding {
        code,
        level,
        observed: observed.to_owned(),
        message: message.to_owned(),
    }
}

fn read_os_release(path: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.trim_matches('"').to_owned()))
        .collect()
}

fn command_output(command: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(command).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn command_exists(command: &str) -> bool {
    Command::new(command)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn root_available_bytes() -> u64 {
    command_output("df", &["-Pk", "/"])
        .and_then(|output| output.lines().last().map(str::to_owned))
        .and_then(|line| {
            line.split_whitespace()
                .nth(3)
                .and_then(|value| value.parse::<u64>().ok())
        })
        .map(|kilobytes| kilobytes * 1024)
        .unwrap_or_default()
}

fn memory_bytes() -> u64 {
    if let Ok(meminfo) = fs::read_to_string("/proc/meminfo")
        && let Some(kilobytes) = meminfo
            .lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
    {
        return kilobytes * 1024;
    }
    command_output("sysctl", &["-n", "hw.memsize"])
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_default()
}

fn secure_boot_enabled() -> Option<bool> {
    let variables = fs::read_dir("/sys/firmware/efi/efivars").ok()?;
    for entry in variables.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("SecureBoot-")
        {
            let bytes = fs::read(entry.path()).ok()?;
            return bytes.get(4).map(|value| *value == 1);
        }
    }
    None
}

fn format_bytes(value: u64) -> String {
    format!("{:.1} GiB", value as f64 / 1024_f64.powi(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_facts() -> HostFacts {
        HostFacts {
            os_id: "ubuntu".into(),
            version_id: "26.04".into(),
            architecture: "amd64".into(),
            desktop: Some("ubuntu:GNOME".into()),
            session_type: Some("wayland".into()),
            systemd_user_session: true,
            root_available_bytes: 30 * 1024 * 1024 * 1024,
            memory_bytes: 16 * 1024 * 1024 * 1024,
            unix_time: 1_800_000_000,
            secure_boot_enabled: Some(false),
            existing_components: vec![],
        }
    }

    #[test]
    fn accepts_the_frozen_target() {
        let report = valid_facts().evaluate();
        assert!(report.can_install());
        assert!(report.blockers().next().is_none());
    }

    #[test]
    fn blocks_unsupported_os_and_architecture() {
        let mut facts = valid_facts();
        facts.version_id = "24.04".into();
        facts.architecture = "arm64".into();
        let report = facts.evaluate();
        assert!(!report.can_install());
        assert!(!report.matches_target_platform());
        assert_eq!(report.blockers().count(), 2);
    }

    #[test]
    fn target_platform_check_ignores_non_platform_install_blockers() {
        let mut facts = valid_facts();
        facts.desktop = None;
        facts.systemd_user_session = false;
        let report = facts.evaluate();
        assert!(!report.can_install());
        assert!(report.matches_target_platform());
    }

    #[test]
    fn warns_for_low_memory_and_x11() {
        let mut facts = valid_facts();
        facts.memory_bytes = 4 * 1024 * 1024 * 1024;
        facts.session_type = Some("x11".into());
        let report = facts.evaluate();
        assert!(report.can_install());
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.level == CheckLevel::Warn)
                .count(),
            2
        );
    }
}
