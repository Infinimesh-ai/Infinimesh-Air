use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const DEVICE_DIRECTORY: &str = "/var/lib/infinimesh-air/device";
const OWNER_FILE: &str = "identity.json";
const PUBLIC_KEY_FILE: &str = "identity.pub";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OwnerRegistration {
    pub schema: u32,
    pub owner_uid: u32,
    pub public_key_sha256: String,
    pub registered_at: u64,
}

pub fn backend_ready() -> bool {
    let public_key = Path::new(DEVICE_DIRECTORY).join(PUBLIC_KEY_FILE);
    fs::metadata(public_key)
        .map(|metadata| metadata.is_file() && metadata.len() == 32)
        .unwrap_or(false)
}

pub fn state() -> Result<Option<OwnerRegistration>> {
    load_at(&Path::new(DEVICE_DIRECTORY).join(OWNER_FILE))
}

pub fn register(owner_uid: u32) -> Result<OwnerRegistration> {
    register_at(Path::new(DEVICE_DIRECTORY), owner_uid)
}

fn register_at(directory: &Path, owner_uid: u32) -> Result<OwnerRegistration> {
    if owner_uid == 0 {
        bail!("the Air owner must be a non-root desktop user")
    }
    let public_key = fs::read(directory.join(PUBLIC_KEY_FILE))
        .context("device identity is not ready for owner registration")?;
    if public_key.len() != 32 {
        bail!("device public key must contain exactly 32 bytes")
    }
    let path = directory.join(OWNER_FILE);
    let fingerprint = hex::encode(Sha256::digest(&public_key));
    if let Some(existing) = load_at(&path)? {
        if existing.owner_uid != owner_uid {
            bail!(
                "this Air device is already registered to local UID {}",
                existing.owner_uid
            )
        }
        if existing.public_key_sha256 != fingerprint {
            bail!("device identity changed; explicit key rotation is required")
        }
        return Ok(existing);
    }

    let registration = OwnerRegistration {
        schema: 1,
        owner_uid,
        public_key_sha256: fingerprint,
        registered_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
    };
    write_atomic(&path, &serde_json::to_vec_pretty(&registration)?)?;
    Ok(registration)
}

fn load_at(path: &Path) -> Result<Option<OwnerRegistration>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    let registration: OwnerRegistration = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid Air owner registration at {}", path.display()))?;
    if registration.schema != 1 || registration.owner_uid == 0 {
        bail!("Air owner registration is unsupported or invalid")
    }
    Ok(Some(registration))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("owner registration has no parent")?;
    fs::create_dir_all(parent)?;
    let temporary = temporary_path(path);
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    output.set_permissions(fs::Permissions::from_mode(0o644))?;
    let result = output.write_all(bytes).and_then(|_| output.sync_all());
    drop(output);
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error).context("cannot persist Air owner registration");
    }
    fs::rename(&temporary, path)?;
    let directory = fs::File::open(parent)?;
    directory.sync_all()?;
    Ok(())
}

fn temporary_path(path: &Path) -> PathBuf {
    path.with_extension(format!("tmp-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_is_idempotent_for_the_same_owner_and_key() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(PUBLIC_KEY_FILE), [7_u8; 32]).unwrap();

        let first = register_at(directory.path(), 1000).unwrap();
        let second = register_at(directory.path(), 1000).unwrap();

        assert_eq!(first, second);
        assert_eq!(
            load_at(&directory.path().join(OWNER_FILE)).unwrap(),
            Some(first)
        );
    }

    #[test]
    fn registration_refuses_root_and_malformed_device_keys() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(PUBLIC_KEY_FILE), b"short").unwrap();
        assert!(register_at(directory.path(), 1000).is_err());
        assert!(register_at(directory.path(), 0).is_err());
    }

    #[test]
    fn registration_does_not_allow_a_second_owner() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(PUBLIC_KEY_FILE), [9_u8; 32]).unwrap();
        register_at(directory.path(), 1000).unwrap();

        assert!(register_at(directory.path(), 1001).is_err());
        assert_eq!(
            load_at(&directory.path().join(OWNER_FILE))
                .unwrap()
                .unwrap()
                .owner_uid,
            1000
        );
    }
}
