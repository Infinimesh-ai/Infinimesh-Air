use air_network::{DefaultRoute, NetworkPolicy};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::NamedTempFile;

#[cfg(unix)]
use std::os::unix::{fs::MetadataExt, fs::PermissionsExt};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub path: PathBuf,
    pub added_at: DateTime<Utc>,
}

impl WorkspaceEntry {
    pub fn from_path(path: PathBuf) -> Result<Self> {
        verify_owned_directory(&path)?;
        Ok(Self {
            path,
            added_at: Utc::now(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceStore {
    pub schema: u32,
    pub workspaces: Vec<WorkspaceEntry>,
}

impl Default for WorkspaceStore {
    fn default() -> Self {
        Self {
            schema: 1,
            workspaces: vec![],
        }
    }
}

impl WorkspaceStore {
    pub fn load() -> Result<Self> {
        let path = config_path("workspaces.json")?;
        if !path.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid workspace metadata at {}", path.display()))
    }

    pub fn add(&mut self, entry: WorkspaceEntry) -> Result<()> {
        if self
            .workspaces
            .iter()
            .any(|existing| existing.path == entry.path)
        {
            return Ok(());
        }
        self.workspaces.push(entry);
        self.workspaces
            .sort_by(|left, right| left.path.cmp(&right.path));
        Ok(())
    }

    pub fn remove(&mut self, path: &Path) -> Option<WorkspaceEntry> {
        let index = self
            .workspaces
            .iter()
            .position(|workspace| workspace.path == path)?;
        Some(self.workspaces.remove(index))
    }

    pub fn save(&self) -> Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        write_private_atomic(&config_path("workspaces.json")?, &json)
    }
}

pub fn config_directory() -> Result<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("HOME and XDG_CONFIG_HOME are unavailable")?;
    Ok(base.join("infinimesh-air"))
}

pub fn config_path(name: &str) -> Result<PathBuf> {
    Ok(config_directory()?.join(name))
}

pub fn load_policy() -> Result<NetworkPolicy> {
    let path = config_path("network-policy.yaml")?;
    if !path.exists() {
        return Ok(NetworkPolicy {
            schema: 1,
            version: 1,
            default_route: DefaultRoute::OpenvpnOverV2raya,
            direct_whitelist: vec![],
        });
    }
    let input = fs::read_to_string(&path)?;
    NetworkPolicy::parse_yaml(&input)
        .with_context(|| format!("invalid staged network policy at {}", path.display()))
}

pub fn save_policy(policy: &NetworkPolicy) -> Result<()> {
    let yaml = policy.to_yaml()?;
    write_private_atomic(&config_path("network-policy.yaml")?, yaml.as_bytes())
}

pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("destination has no parent directory")?;
    fs::create_dir_all(parent)?;
    #[cfg(unix)]
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;

    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    #[cfg(unix)]
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("cannot atomically write {}", path.display()))?;
    Ok(())
}

fn verify_owned_directory(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        bail!("workspace must be a directory")
    }
    #[cfg(unix)]
    {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|value| value.trim().parse::<u32>().ok())
            .context("cannot determine the current user UID")?;
        if metadata.uid() != uid {
            bail!("workspace must be owned by the current user")
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_store_is_idempotent_for_duplicates() {
        let directory = tempfile::tempdir().unwrap();
        let entry = WorkspaceEntry::from_path(directory.path().to_path_buf()).unwrap();
        let mut store = WorkspaceStore::default();
        store.add(entry.clone()).unwrap();
        store.add(entry).unwrap();
        assert_eq!(store.workspaces.len(), 1);
    }

    #[test]
    fn workspace_removal_only_changes_the_authorization_store() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_path_buf();
        let entry = WorkspaceEntry::from_path(path.clone()).unwrap();
        let mut store = WorkspaceStore::default();
        store.add(entry.clone()).unwrap();

        assert_eq!(store.remove(&path), Some(entry));
        assert!(store.workspaces.is_empty());
        assert!(path.is_dir());
        assert!(store.remove(&path).is_none());
    }
}
