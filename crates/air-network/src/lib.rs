use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};
use thiserror::Error;
use url::Host;

pub const MAX_RULES: usize = 128;
pub const MAX_DOMAINS_PER_RULE: usize = 32;
pub const MAX_CIDRS_PER_RULE: usize = 32;
pub const MAX_PORTS_PER_RULE: usize = 64;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultRoute {
    OpenvpnOverV2raya,
    V2rayaTransparent,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManagedApplication {
    Rustdesk,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkPolicy {
    pub schema: u32,
    pub version: u64,
    pub default_route: DefaultRoute,
    #[serde(default)]
    pub direct_whitelist: Vec<WhitelistRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WhitelistRule {
    pub id: String,
    #[serde(default)]
    pub built_in: bool,
    #[serde(rename = "match")]
    pub matcher: RuleMatch,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RuleMatch {
    pub application: Option<ManagedApplication>,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub cidrs: Vec<IpNet>,
    #[serde(default)]
    pub ports: Vec<u16>,
    #[serde(default)]
    pub protocols: BTreeSet<TransportProtocol>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainQuery<'a> {
    pub application: Option<ManagedApplication>,
    pub domain: Option<&'a str>,
    pub address: Option<IpAddr>,
    pub port: u16,
    pub protocol: TransportProtocol,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExplainResult {
    pub direct: bool,
    pub matched_rule: Option<String>,
    pub reason: String,
}

impl NetworkPolicy {
    pub fn parse_yaml(input: &str) -> Result<Self, PolicyError> {
        let policy: Self = serde_yaml::from_str(input)?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn to_yaml(&self) -> Result<String, PolicyError> {
        self.validate()?;
        Ok(serde_yaml::to_string(self)?)
    }

    pub fn validate(&self) -> Result<(), PolicyError> {
        if self.schema != 1 {
            return Err(PolicyError::UnsupportedSchema(self.schema));
        }
        if self.version == 0 {
            return Err(PolicyError::InvalidVersion);
        }
        if self.direct_whitelist.len() > MAX_RULES {
            return Err(PolicyError::TooManyRules(self.direct_whitelist.len()));
        }

        let mut ids = BTreeSet::new();
        for rule in &self.direct_whitelist {
            validate_identifier(&rule.id)?;
            if !ids.insert(&rule.id) {
                return Err(PolicyError::DuplicateRule(rule.id.clone()));
            }
            rule.validate()?;
        }

        let mut signatures = BTreeMap::new();
        for rule in &self.direct_whitelist {
            let signature = rule.matcher.signature();
            if let Some(existing) = signatures.insert(signature, &rule.id) {
                return Err(PolicyError::ConflictingRules {
                    first: existing.clone(),
                    second: rule.id.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn explain(&self, query: ExplainQuery<'_>) -> ExplainResult {
        for rule in self.direct_whitelist.iter().filter(|rule| !rule.built_in) {
            if rule.matcher.matches(&query) {
                return matched(rule, "explicit direct-whitelist rule matched");
            }
        }
        for rule in self.direct_whitelist.iter().filter(|rule| rule.built_in) {
            if rule.matcher.matches(&query) {
                return matched(rule, "built-in managed application rule matched");
            }
        }
        ExplainResult {
            direct: false,
            matched_rule: None,
            reason: match self.default_route {
                DefaultRoute::OpenvpnOverV2raya => {
                    "no direct rule matched; traffic remains on OpenVPN over v2rayA"
                }
                DefaultRoute::V2rayaTransparent => {
                    "no direct rule matched; traffic remains on the v2rayA protected route"
                }
            }
            .to_owned(),
        }
    }
}

impl WhitelistRule {
    fn validate(&self) -> Result<(), PolicyError> {
        if self.matcher.domains.len() > MAX_DOMAINS_PER_RULE
            || self.matcher.cidrs.len() > MAX_CIDRS_PER_RULE
            || self.matcher.ports.len() > MAX_PORTS_PER_RULE
        {
            return Err(PolicyError::RuleLimit(self.id.clone()));
        }
        if self.matcher.protocols.is_empty() {
            return Err(PolicyError::MissingProtocols(self.id.clone()));
        }
        if self.matcher.ports.is_empty() && !self.is_builtin_rustdesk_application_rule() {
            return Err(PolicyError::MissingPorts(self.id.clone()));
        }
        if self.matcher.domains.is_empty()
            && self.matcher.cidrs.is_empty()
            && !self.is_builtin_rustdesk_application_rule()
        {
            return Err(PolicyError::MissingTarget(self.id.clone()));
        }
        if self.built_in && !self.is_builtin_rustdesk_application_rule() {
            return Err(PolicyError::InvalidBuiltinRule(self.id.clone()));
        }
        for domain in &self.matcher.domains {
            normalize_domain(domain)?;
        }
        Ok(())
    }

    fn is_builtin_rustdesk_application_rule(&self) -> bool {
        self.built_in
            && self.matcher.application == Some(ManagedApplication::Rustdesk)
            && self.matcher.domains.is_empty()
            && self.matcher.cidrs.is_empty()
    }
}

impl RuleMatch {
    fn signature(&self) -> String {
        let mut domains: Vec<_> = self
            .domains
            .iter()
            .filter_map(|domain| normalize_domain(domain).ok())
            .collect();
        domains.sort();
        let mut cidrs: Vec<_> = self.cidrs.iter().map(ToString::to_string).collect();
        cidrs.sort();
        let mut ports = self.ports.clone();
        ports.sort_unstable();
        format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}",
            self.application, domains, cidrs, ports, self.protocols
        )
    }

    fn matches(&self, query: &ExplainQuery<'_>) -> bool {
        if self.application.is_some() && self.application != query.application {
            return false;
        }
        if !self.protocols.contains(&query.protocol) {
            return false;
        }
        if !self.ports.is_empty() && !self.ports.contains(&query.port) {
            return false;
        }

        let domain_matches = query.domain.is_some_and(|candidate| {
            normalize_domain(candidate).is_ok_and(|normalized| {
                self.domains
                    .iter()
                    .any(|domain| normalize_domain(domain).is_ok_and(|rule| rule == normalized))
            })
        });
        let address_matches = query
            .address
            .is_some_and(|address| self.cidrs.iter().any(|network| network.contains(&address)));

        if self.domains.is_empty() && self.cidrs.is_empty() {
            return self.application == Some(ManagedApplication::Rustdesk);
        }
        domain_matches || address_matches
    }
}

fn matched(rule: &WhitelistRule, reason: &str) -> ExplainResult {
    ExplainResult {
        direct: true,
        matched_rule: Some(rule.id.clone()),
        reason: reason.to_owned(),
    }
}

fn validate_identifier(value: &str) -> Result<(), PolicyError> {
    let valid = (3..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(PolicyError::InvalidRuleId(value.to_owned()))
    }
}

pub fn normalize_domain(value: &str) -> Result<String, PolicyError> {
    let trimmed = value.trim().trim_end_matches('.');
    if trimmed.len() > 253 || trimmed.is_empty() || trimmed.contains(['/', ':', '@']) {
        return Err(PolicyError::InvalidDomain(value.to_owned()));
    }
    match Host::parse(trimmed) {
        Ok(Host::Domain(domain)) if domain.contains('.') => Ok(domain.to_ascii_lowercase()),
        _ => Err(PolicyError::InvalidDomain(value.to_owned())),
    }
}

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("network policy YAML is invalid: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("unsupported network policy schema {0}")]
    UnsupportedSchema(u32),
    #[error("network policy version must be positive")]
    InvalidVersion,
    #[error("network policy contains {0} rules; the limit is {MAX_RULES}")]
    TooManyRules(usize),
    #[error("invalid rule id: {0}")]
    InvalidRuleId(String),
    #[error("duplicate rule id: {0}")]
    DuplicateRule(String),
    #[error("rule {0} exceeds a field limit")]
    RuleLimit(String),
    #[error("rule {0} must declare a protocol")]
    MissingProtocols(String),
    #[error("rule {0} must limit direct traffic to explicit ports")]
    MissingPorts(String),
    #[error("rule {0} must include a domain or CIDR target")]
    MissingTarget(String),
    #[error("rule {0} is not an allowed built-in rule")]
    InvalidBuiltinRule(String),
    #[error("invalid domain: {0}")]
    InvalidDomain(String),
    #[error("rules {first} and {second} have the same match conditions")]
    ConflictingRules { first: String, second: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> NetworkPolicy {
        NetworkPolicy {
            schema: 1,
            version: 3,
            default_route: DefaultRoute::OpenvpnOverV2raya,
            direct_whitelist: vec![
                WhitelistRule {
                    id: "rustdesk-app".into(),
                    built_in: true,
                    matcher: RuleMatch {
                        application: Some(ManagedApplication::Rustdesk),
                        protocols: [TransportProtocol::Tcp, TransportProtocol::Udp]
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    },
                },
                WhitelistRule {
                    id: "direct-service-ip".into(),
                    built_in: false,
                    matcher: RuleMatch {
                        cidrs: vec!["198.51.100.10/32".parse().unwrap()],
                        ports: vec![443],
                        protocols: [TransportProtocol::Tcp].into_iter().collect(),
                        ..Default::default()
                    },
                },
            ],
        }
    }

    #[test]
    fn validates_and_round_trips_yaml() {
        let value = policy();
        let yaml = value.to_yaml().unwrap();
        assert_eq!(NetworkPolicy::parse_yaml(&yaml).unwrap(), value);
    }

    #[test]
    fn refuses_unbounded_custom_application_rules() {
        let mut value = policy();
        value.direct_whitelist.push(WhitelistRule {
            id: "unsafe-app".into(),
            built_in: false,
            matcher: RuleMatch {
                application: Some(ManagedApplication::Rustdesk),
                protocols: [TransportProtocol::Tcp].into_iter().collect(),
                ..Default::default()
            },
        });
        assert!(matches!(
            value.validate(),
            Err(PolicyError::MissingPorts(_))
        ));
    }

    #[test]
    fn explains_explicit_cidr_match() {
        let result = policy().explain(ExplainQuery {
            application: None,
            domain: None,
            address: Some("198.51.100.10".parse().unwrap()),
            port: 443,
            protocol: TransportProtocol::Tcp,
        });
        assert!(result.direct);
        assert_eq!(result.matched_rule.as_deref(), Some("direct-service-ip"));
    }

    #[test]
    fn unmatched_traffic_never_falls_back_to_direct() {
        let result = policy().explain(ExplainQuery {
            application: None,
            domain: Some("example.com"),
            address: Some("203.0.113.1".parse().unwrap()),
            port: 443,
            protocol: TransportProtocol::Tcp,
        });
        assert!(!result.direct);
        assert!(result.reason.contains("OpenVPN over v2rayA"));
    }
}
