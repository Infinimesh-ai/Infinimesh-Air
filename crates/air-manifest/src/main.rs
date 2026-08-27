use air_manifest::{CompatibilityManifest, SignedManifest};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clap::{Parser, Subcommand};
use ed25519_dalek::{Signer, SigningKey};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Parser)]
#[command(
    name = "air-manifest",
    version,
    about = "Offline Air release manifest signer"
)]
struct Cli {
    #[command(subcommand)]
    command: CommandName,
}

#[derive(Debug, Subcommand)]
enum CommandName {
    Sign {
        manifest: PathBuf,
        #[arg(long)]
        private_key: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        public_key_output: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        CommandName::Sign {
            manifest,
            private_key,
            output,
            public_key_output,
        } => sign(
            &manifest,
            &private_key,
            &output,
            public_key_output.as_deref(),
        ),
    }
}

fn sign(
    manifest_path: &Path,
    private_key_path: &Path,
    output_path: &Path,
    public_key_output: Option<&Path>,
) -> Result<()> {
    verify_private_key_permissions(private_key_path)?;
    let private_key = decode_key(&fs::read(private_key_path)?)?;
    let signing_key = SigningKey::from_bytes(&private_key);
    let manifest: CompatibilityManifest = serde_json::from_slice(
        &fs::read(manifest_path)
            .with_context(|| format!("cannot read {}", manifest_path.display()))?,
    )
    .context("release manifest is not valid JSON")?;
    manifest.validate()?;
    let canonical = serde_jcs::to_vec(&manifest)?;
    let envelope = SignedManifest {
        manifest,
        signature: BASE64.encode(signing_key.sign(&canonical).to_bytes()),
    };
    write_new(output_path, &serde_json::to_vec_pretty(&envelope)?, 0o644)?;
    if let Some(path) = public_key_output {
        write_new(path, signing_key.verifying_key().as_bytes(), 0o644)?;
    }
    println!(
        "signed compatibility manifest written to {}",
        output_path.display()
    );
    Ok(())
}

fn verify_private_key_permissions(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("cannot inspect private key {}", path.display()))?;
    if !metadata.file_type().is_file() {
        bail!("private key must be a regular file")
    }
    if metadata.mode() & 0o077 != 0 {
        bail!("private key must not be readable or writable by group or other users")
    }
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|value| value.trim().parse::<u32>().ok())
        .context("cannot determine the current user UID")?;
    if metadata.uid() != uid {
        bail!("private key must be owned by the signing user")
    }
    Ok(())
}

fn decode_key(bytes: &[u8]) -> Result<[u8; 32]> {
    if let Ok(raw) = <[u8; 32]>::try_from(bytes) {
        return Ok(raw);
    }
    let text = std::str::from_utf8(bytes)
        .context("private key must be raw bytes, hex, or base64")?
        .trim();
    let decoded = hex::decode(text)
        .or_else(|_| BASE64.decode(text))
        .context("private key is not valid hex or base64")?;
    decoded
        .try_into()
        .map_err(|_| anyhow::anyhow!("private key must decode to exactly 32 bytes"))
}

fn write_new(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(path)
        .with_context(|| format!("refusing to overwrite output {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
