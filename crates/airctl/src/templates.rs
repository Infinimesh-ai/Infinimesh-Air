use air_network::NetworkPolicy;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use crate::state::write_private_atomic;

pub const TEMPLATE_SCHEMA: u32 = 1;
pub const TEMPLATE_TARGET: &str = "ubuntu-26.04-amd64";
const MAX_TEMPLATE_BYTES: u64 = 512 * 1024;
const KNOWN_COMPONENTS: &[&str] = &[
    "claude",
    "codex",
    "cc_switch",
    "happy",
    "v2raya",
    "openvpn",
    "ibus",
    "rime",
    "rustdesk",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AirTemplate {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub revision: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub target: String,
    pub origin: TemplateOrigin,
    #[serde(default)]
    pub components: Vec<TemplateComponent>,
    pub git: Option<GitTemplate>,
    #[serde(default)]
    pub workspaces: Vec<TemplateWorkspace>,
    pub network_policy: Option<NetworkPolicy>,
    #[serde(default)]
    pub required_inputs: Vec<TemplateInput>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TemplateOrigin {
    Blank,
    Captured,
    Imported,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TemplateComponent {
    pub id: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitTemplate {
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub default_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TemplateWorkspace {
    pub relative_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TemplateInput {
    pub id: String,
    pub label: String,
    pub kind: TemplateInputKind,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TemplateInputKind {
    Text,
    Email,
    Secret,
    Directory,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplateSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub revision: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub origin: TemplateOrigin,
    pub component_count: usize,
    pub workspace_count: usize,
    pub includes_git_identity: bool,
}

impl AirTemplate {
    pub fn blank(
        name: String,
        description: Option<String>,
        component_ids: &[String],
    ) -> Result<Self> {
        let now = Utc::now();
        let template = Self {
            schema: TEMPLATE_SCHEMA,
            id: generated_id(&name),
            name,
            description,
            revision: 1,
            created_at: now,
            updated_at: now,
            target: TEMPLATE_TARGET.into(),
            origin: TemplateOrigin::Blank,
            components: component_ids
                .iter()
                .map(|id| TemplateComponent {
                    id: id.clone(),
                    version: None,
                })
                .collect(),
            git: None,
            workspaces: vec![],
            network_policy: None,
            required_inputs: vec![],
        };
        template.validate()?;
        Ok(template)
    }

    pub fn captured(
        name: String,
        description: Option<String>,
        components: Vec<TemplateComponent>,
        git: Option<GitTemplate>,
        workspaces: Vec<TemplateWorkspace>,
        network_policy: Option<NetworkPolicy>,
    ) -> Result<Self> {
        let now = Utc::now();
        let template = Self {
            schema: TEMPLATE_SCHEMA,
            id: generated_id(&name),
            name,
            description,
            revision: 1,
            created_at: now,
            updated_at: now,
            target: TEMPLATE_TARGET.into(),
            origin: TemplateOrigin::Captured,
            components,
            git,
            workspaces,
            network_policy,
            required_inputs: vec![],
        };
        template.validate()?;
        Ok(template)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
            bail!("template exceeds the 512 KiB size limit")
        }
        let template: Self =
            serde_json::from_slice(bytes).context("template is not valid Air JSON")?;
        template.validate()?;
        Ok(template)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != TEMPLATE_SCHEMA {
            bail!("unsupported template schema {}", self.schema)
        }
        validate_id(&self.id, "template id")?;
        validate_text(&self.name, "template name", 2, 80)?;
        if let Some(description) = &self.description {
            validate_text(description, "template description", 1, 240)?;
        }
        if self.revision == 0 {
            bail!("template revision must be positive")
        }
        if self.target != TEMPLATE_TARGET {
            bail!("template target must be {TEMPLATE_TARGET}")
        }
        if self.components.len() > KNOWN_COMPONENTS.len() {
            bail!("template contains too many components")
        }
        let mut seen_components = std::collections::BTreeSet::new();
        for component in &self.components {
            if !KNOWN_COMPONENTS.contains(&component.id.as_str()) {
                bail!("unknown template component: {}", component.id)
            }
            if !seen_components.insert(&component.id) {
                bail!("duplicate template component: {}", component.id)
            }
            if let Some(version) = &component.version {
                validate_text(version, "component version", 1, 200)?;
            }
        }
        if let Some(git) = &self.git {
            for (value, label) in [
                (&git.user_name, "Git user name"),
                (&git.user_email, "Git user email"),
                (&git.default_branch, "Git default branch"),
            ] {
                if let Some(value) = value {
                    validate_text(value, label, 1, 160)?;
                }
            }
        }
        if self.workspaces.len() > 64 {
            bail!("template contains too many Workspace paths")
        }
        for workspace in &self.workspaces {
            validate_relative_workspace(&workspace.relative_path)?;
        }
        if let Some(policy) = &self.network_policy {
            policy.validate()?;
        }
        if self.required_inputs.len() > 64 {
            bail!("template contains too many requested inputs")
        }
        let mut seen_inputs = std::collections::BTreeSet::new();
        for input in &self.required_inputs {
            validate_id(&input.id, "input id")?;
            validate_text(&input.label, "input label", 1, 80)?;
            if !seen_inputs.insert(&input.id) {
                bail!("duplicate template input: {}", input.id)
            }
        }
        Ok(())
    }

    pub fn summary(&self) -> TemplateSummary {
        TemplateSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
            origin: self.origin,
            component_count: self.components.len(),
            workspace_count: self.workspaces.len(),
            includes_git_identity: self
                .git
                .as_ref()
                .is_some_and(|git| git.user_name.is_some() || git.user_email.is_some()),
        }
    }
}

pub struct TemplateStore {
    directory: PathBuf,
}

impl TemplateStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn list(&self) -> Result<Vec<TemplateSummary>> {
        if !self.directory.exists() {
            return Ok(vec![]);
        }
        let mut templates = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if !metadata.is_file()
                || entry.path().extension().and_then(|value| value.to_str()) != Some("airtemplate")
                || metadata.len() > MAX_TEMPLATE_BYTES
            {
                continue;
            }
            let template = AirTemplate::parse(&fs::read(entry.path())?)?;
            templates.push(template.summary());
        }
        templates.sort_by_key(|template| Reverse(template.updated_at));
        Ok(templates)
    }

    pub fn save(&self, template: &AirTemplate) -> Result<()> {
        template.validate()?;
        fs::create_dir_all(&self.directory)?;
        let bytes = serde_json::to_vec_pretty(template)?;
        write_private_atomic(&self.path(&template.id)?, &bytes)
    }

    pub fn load(&self, id: &str) -> Result<AirTemplate> {
        validate_id(id, "template id")?;
        let path = self.path(id)?;
        AirTemplate::parse(&fs::read(&path).with_context(|| format!("template not found: {id}"))?)
    }

    pub fn import(&self, bytes: &[u8]) -> Result<AirTemplate> {
        let mut template = AirTemplate::parse(bytes)?;
        template.id = generated_id(&template.name);
        template.origin = TemplateOrigin::Imported;
        template.created_at = Utc::now();
        template.updated_at = template.created_at;
        template.validate()?;
        self.save(&template)?;
        Ok(template)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        validate_id(id, "template id")?;
        let path = self.path(id)?;
        fs::remove_file(&path).with_context(|| format!("template not found: {id}"))
    }

    pub fn export(&self, id: &str, output: &Path) -> Result<()> {
        let template = self.load(id)?;
        let bytes = serde_json::to_vec_pretty(&template)?;
        let parent = output
            .parent()
            .context("export destination has no parent directory")?;
        if !parent.is_dir() {
            bail!("export destination directory does not exist")
        }
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options
            .open(output)
            .with_context(|| format!("cannot create export file {}", output.display()))?;
        if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(output);
            return Err(error)
                .with_context(|| format!("cannot export template to {}", output.display()));
        }
        Ok(())
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        validate_id(id, "template id")?;
        Ok(self.directory.join(format!("{id}.airtemplate")))
    }
}

pub fn portable_workspace_path(path: &Path, home: &Path) -> Option<TemplateWorkspace> {
    let relative = path.strip_prefix(home).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let value = relative.to_string_lossy().replace('\\', "/");
    validate_relative_workspace(&value).ok()?;
    Some(TemplateWorkspace {
        relative_path: value,
    })
}

fn generated_id(name: &str) -> String {
    let slug = name
        .chars()
        .flat_map(char::to_lowercase)
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("-");
    let prefix = if slug.len() >= 2 {
        slug
    } else {
        "template".into()
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos:x}", prefix.chars().take(48).collect::<String>())
}

fn validate_id(value: &str, label: &str) -> Result<()> {
    if (2..=96).contains(&value.len())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
    {
        Ok(())
    } else {
        bail!("{label} is invalid")
    }
}

fn validate_text(value: &str, label: &str, minimum: usize, maximum: usize) -> Result<()> {
    let length = value.chars().count();
    if !(minimum..=maximum).contains(&length) || value.chars().any(char::is_control) {
        bail!("{label} must contain {minimum} to {maximum} printable characters")
    }
    Ok(())
}

fn validate_relative_workspace(value: &str) -> Result<()> {
    validate_text(value, "Workspace path", 1, 240)?;
    let path = Path::new(value);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        bail!("Workspace paths must be relative to the user's home directory")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> AirTemplate {
        AirTemplate::captured(
            "Developer setup".into(),
            Some("Portable local configuration".into()),
            vec![TemplateComponent {
                id: "codex".into(),
                version: Some("1.2.3".into()),
            }],
            Some(GitTemplate {
                user_name: Some("Developer".into()),
                user_email: Some("developer@example.com".into()),
                default_branch: Some("main".into()),
            }),
            vec![TemplateWorkspace {
                relative_path: "Infinimesh/Workspaces/demo".into(),
            }],
            None,
        )
        .unwrap()
    }

    #[test]
    fn template_round_trip_contains_no_secret_value_field() {
        let value = template();
        let json = serde_json::to_vec_pretty(&value).unwrap();
        assert!(!String::from_utf8_lossy(&json).contains("api_key"));
        assert_eq!(AirTemplate::parse(&json).unwrap(), value);
    }

    #[test]
    fn store_imports_without_overwriting_the_source_identity() {
        let directory = tempfile::tempdir().unwrap();
        let store = TemplateStore::new(directory.path().to_path_buf());
        let source = template();
        store.save(&source).unwrap();
        let imported = store
            .import(&serde_json::to_vec_pretty(&source).unwrap())
            .unwrap();

        assert_ne!(source.id, imported.id);
        assert_eq!(imported.origin, TemplateOrigin::Imported);
        assert_eq!(store.list().unwrap().len(), 2);
        store.delete(&source.id).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
    }

    #[test]
    fn export_refuses_to_overwrite_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let store = TemplateStore::new(directory.path().join("store"));
        let source = template();
        store.save(&source).unwrap();
        let output = directory.path().join("developer.airtemplate");

        store.export(&source.id, &output).unwrap();
        assert_eq!(
            AirTemplate::parse(&fs::read(&output).unwrap()).unwrap(),
            source
        );
        assert!(store.export(&source.id, &output).is_err());
    }

    #[test]
    fn rejects_unknown_fields_and_nonportable_workspace_paths() {
        let mut value = serde_json::to_value(template()).unwrap();
        value["api_key"] = serde_json::Value::String("must-not-enter-template".into());
        assert!(AirTemplate::parse(&serde_json::to_vec(&value).unwrap()).is_err());

        let mut value = template();
        value.workspaces[0].relative_path = "/Users/someone/private".into();
        assert!(value.validate().is_err());
    }

    #[test]
    fn only_captures_workspaces_below_the_current_home() {
        let home = Path::new("/home/developer");
        assert_eq!(
            portable_workspace_path(Path::new("/home/developer/Projects/demo"), home)
                .unwrap()
                .relative_path,
            "Projects/demo"
        );
        assert!(portable_workspace_path(Path::new("/srv/shared"), home).is_none());
    }
}
