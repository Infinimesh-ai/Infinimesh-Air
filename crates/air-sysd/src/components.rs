use air_core::{ComponentId, ComponentState};
use air_manifest::{
    InstallRecipe, ManifestComponent, ManifestVerifier, SignedManifest, validate_component_source,
    verifying_key_from_bytes,
};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
    process::Command,
};
use tar::Archive;

const MANIFEST_PATH: &str = "/usr/share/infinimesh-air/compatibility/compatibility.signed.json";
const PUBLIC_KEY_PATH: &str = "/usr/share/infinimesh-air/compatibility/compatibility-ed25519.pub";
const MINIMUM_EPOCH_PATH: &str = "/var/lib/infinimesh-air/manifest-minimum-epoch";
const CACHE_ROOT: &str = "/var/cache/infinimesh-air/artifacts";
const INSTALL_ROOT: &str = "/opt/infinimesh-air/components";
const JOURNAL_DIRECTORY: &str = "/var/lib/infinimesh-air/update-journal";
const RIME_LINK: &str = "/usr/share/infinimesh-air/rime-data";
const MAX_ARTIFACT_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 20_000;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
struct ActiveManifest {
    signed: SignedManifest,
    epoch: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ComponentJournal {
    schema: u32,
    component_id: String,
    manifest_version: u64,
    before_version: Option<String>,
    before_link: Option<PathBuf>,
    previous_artifact: Option<PathBuf>,
    artifact_path: PathBuf,
    after_version: String,
    #[serde(default)]
    installed_sha256: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RimeMarker {
    schema: u32,
    manifest_version: u64,
    tree_sha256: String,
}

pub fn backend_ready() -> bool {
    Path::new(MANIFEST_PATH).is_file()
        && Path::new(PUBLIC_KEY_PATH).is_file()
        && active_manifest().is_ok()
}

pub fn active_epoch() -> Option<u64> {
    active_manifest().ok().map(|manifest| manifest.epoch)
}

pub fn is_managed(component_id: ComponentId) -> bool {
    manifest_id(component_id).is_some()
}

pub fn state(component_id: ComponentId) -> Result<ComponentState> {
    let id = manifest_id(component_id).context("component is not managed by this backend")?;
    let active = match active_manifest() {
        Ok(active) => active,
        Err(_) => {
            return Ok(ComponentState {
                schema: 1,
                component_id: id.into(),
                available: false,
                required: false,
                installed: false,
                managed_by_air: false,
                manifest_version: None,
                versions: BTreeMap::from([(id.into(), None)]),
            });
        }
    };
    let component = match active.signed.manifest.components.get(id) {
        Some(component) if component.enabled => component,
        component => {
            return Ok(ComponentState {
                schema: 1,
                component_id: id.into(),
                available: false,
                required: component.is_some_and(|component| component.required),
                installed: false,
                managed_by_air: false,
                manifest_version: Some(active.epoch),
                versions: BTreeMap::from([(id.into(), None)]),
            });
        }
    };
    let expected = pinned_version(component)?;
    let observed = observed_version(id, component, active.epoch)?;
    let journal = latest_journal(id)?;
    let managed = journal.as_ref().is_some_and(|journal| {
        journal.after_version == expected && journal.manifest_version == active.epoch
    });
    Ok(ComponentState {
        schema: 1,
        component_id: id.into(),
        available: true,
        required: component.required,
        installed: observed.as_deref() == Some(expected.as_str()),
        managed_by_air: managed,
        manifest_version: Some(active.epoch),
        versions: BTreeMap::from([(id.into(), observed)]),
    })
}

pub fn install(component_id: ComponentId, manifest_version: u64) -> Result<()> {
    let id = manifest_id(component_id).context("component is not managed by this backend")?;
    let active = active_manifest()?;
    if active.epoch != manifest_version {
        bail!(
            "requested manifest epoch {manifest_version} does not match verified epoch {}",
            active.epoch
        )
    }
    let component = active.signed.manifest.component(id)?;
    let recipe = component
        .install
        .as_ref()
        .context("verified component has no install recipe")?;
    let expected = pinned_version(component)?;
    if observed_version(id, component, active.epoch)?.as_deref() == Some(expected.as_str()) {
        record_minimum_epoch(active.epoch)?;
        return Ok(());
    }

    let artifact = download_verified(id, component, active.epoch)?;
    let before_version = observed_version(id, component, active.epoch)?;
    let previous = latest_journal(id)?;
    let before_link = active_link(recipe)?;
    let previous_artifact = previous.as_ref().and_then(|journal| {
        (Some(journal.after_version.as_str()) == before_version.as_deref()
            && journal.artifact_path.is_file())
        .then(|| journal.artifact_path.clone())
    });
    if before_version.is_some() && previous_artifact.is_none() {
        bail!("refusing to replace an existing {id} installation that Air cannot roll back")
    }

    let mut journal = ComponentJournal {
        schema: 1,
        component_id: id.into(),
        manifest_version: active.epoch,
        before_version,
        before_link,
        previous_artifact,
        artifact_path: artifact.clone(),
        after_version: expected.clone(),
        installed_sha256: None,
    };
    persist_journal(&journal)?;
    record_minimum_epoch(active.epoch)?;

    let result = apply_recipe(id, component, recipe, active.epoch, &artifact).and_then(|()| {
        journal.installed_sha256 = installed_payload_hash(id, recipe, active.epoch)?;
        persist_journal(&journal)?;
        let observed = observed_version(id, component, active.epoch)?;
        if observed.as_deref() != Some(expected.as_str()) {
            bail!("component verification failed: expected {expected}, observed {observed:?}")
        }
        Ok(())
    });
    if let Err(error) = result {
        let rollback = rollback_journal(&journal, recipe);
        return Err(match rollback {
            Ok(()) => error.context("component installation failed; original state was restored"),
            Err(rollback_error) => error.context(format!(
                "component installation failed and rollback also failed: {rollback_error}"
            )),
        });
    }
    Ok(())
}

pub fn remove(component_id: ComponentId, _preserve_user_data: bool) -> Result<()> {
    let id = manifest_id(component_id).context("component is not managed by this backend")?;
    let active = active_manifest()?;
    let component = active.signed.manifest.component(id)?;
    let recipe = component
        .install
        .as_ref()
        .context("verified component has no install recipe")?;
    let journal = latest_journal(id)?.context("no Air component journal is available")?;
    rollback_journal(&journal, recipe)
}

fn active_manifest() -> Result<ActiveManifest> {
    let signed: SignedManifest = serde_json::from_slice(
        &fs::read(MANIFEST_PATH).with_context(|| format!("cannot read {MANIFEST_PATH}"))?,
    )
    .context("installed compatibility manifest is invalid")?;
    let key = decode_public_key(
        &fs::read(PUBLIC_KEY_PATH).with_context(|| format!("cannot read {PUBLIC_KEY_PATH}"))?,
    )?;
    let minimum_epoch = fs::read_to_string(MINIMUM_EPOCH_PATH)
        .ok()
        .map(|value| value.trim().parse::<u64>())
        .transpose()
        .context("recorded compatibility epoch is invalid")?
        .unwrap_or(0);
    let verified =
        ManifestVerifier::new(verifying_key_from_bytes(&key)?, minimum_epoch).verify(&signed)?;
    Ok(ActiveManifest {
        epoch: verified.release_epoch,
        signed,
    })
}

fn decode_public_key(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() == 32 {
        return Ok(bytes.to_vec());
    }
    let text = std::str::from_utf8(bytes)
        .context("compatibility public key is neither raw bytes nor base64 text")?
        .trim();
    let decoded = BASE64
        .decode(text)
        .context("compatibility public key is not valid base64")?;
    if decoded.len() != 32 {
        bail!("compatibility public key must decode to 32 bytes")
    }
    Ok(decoded)
}

fn record_minimum_epoch(epoch: u64) -> Result<()> {
    let path = Path::new(MINIMUM_EPOCH_PATH);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    writeln!(file, "{epoch}")?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn download_verified(id: &str, component: &ManifestComponent, epoch: u64) -> Result<PathBuf> {
    let source = component
        .source
        .as_ref()
        .context("component has no artifact source")?;
    validate_component_source(id, source)?;
    let directory = Path::new(CACHE_ROOT).join(id);
    fs::create_dir_all(&directory)?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    let destination = directory.join(format!("{epoch}.artifact"));
    if destination.is_file() && verify_file_hash(component, &destination).is_ok() {
        return Ok(destination);
    }

    let redirect_component = id.to_owned();
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many artifact redirects");
            }
            if validate_component_source(&redirect_component, attempt.url()).is_err() {
                return attempt.error("artifact redirect left the component source allowlist");
            }
            attempt.follow()
        }))
        .build()
        .context("cannot prepare the HTTPS artifact client")?;
    let mut response = client
        .get(source.clone())
        .send()
        .with_context(|| format!("cannot download {id} from its verified official source"))?
        .error_for_status()
        .context("official artifact server returned an error")?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ARTIFACT_BYTES)
    {
        bail!("component artifact exceeds the 1 GiB limit")
    }

    let temporary = destination.with_extension(format!("part-{}", std::process::id()));
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    output.set_permissions(fs::Permissions::from_mode(0o600))?;
    let copied = std::io::copy(
        &mut response.by_ref().take(MAX_ARTIFACT_BYTES + 1),
        &mut output,
    )?;
    if copied > MAX_ARTIFACT_BYTES {
        let _ = fs::remove_file(&temporary);
        bail!("component artifact exceeds the 1 GiB limit")
    }
    output.sync_all()?;
    if let Err(error) = verify_file_hash(component, &temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &destination)?;
    Ok(destination)
}

fn verify_file_hash(component: &ManifestComponent, path: &Path) -> Result<()> {
    let expected = component
        .sha256
        .as_deref()
        .context("component has no artifact SHA-256")?;
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    let actual = hex::encode(hasher.finalize());
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        bail!("artifact hash mismatch: expected {expected}, got {actual}")
    }
}

fn apply_recipe(
    id: &str,
    component: &ManifestComponent,
    recipe: &InstallRecipe,
    epoch: u64,
    artifact: &Path,
) -> Result<()> {
    match recipe {
        InstallRecipe::DebianPackage { package } => {
            verify_debian_artifact(component, package, artifact)?;
            run_apt(["install", "-y", "--no-install-recommends"], Some(artifact))
        }
        InstallRecipe::Executable { command } => {
            let directory = Path::new(INSTALL_ROOT).join(id).join(epoch.to_string());
            fs::create_dir_all(&directory)?;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))?;
            let executable = directory.join(command);
            fs::copy(artifact, &executable)?;
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
            replace_symlink(&executable, &Path::new("/usr/local/bin").join(command))
        }
        InstallRecipe::ExecutableTarGz { command, member } => {
            let directory = Path::new(INSTALL_ROOT).join(id).join(epoch.to_string());
            fs::create_dir_all(&directory)?;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))?;
            let executable = directory.join(command);
            if executable.is_file() {
                fs::remove_file(&executable)?;
            }
            extract_executable(artifact, member, &executable)?;
            replace_symlink(&executable, &Path::new("/usr/local/bin").join(command))
        }
        InstallRecipe::RimeData => install_rime_archive(artifact, epoch),
    }
}

fn verify_debian_artifact(
    component: &ManifestComponent,
    package: &str,
    artifact: &Path,
) -> Result<()> {
    let observed_package = dpkg_deb_field(artifact, "Package")?;
    if observed_package != package {
        bail!("Debian artifact package is {observed_package}, expected {package}")
    }
    let expected_version = pinned_version(component)?;
    let observed_version = dpkg_deb_field(artifact, "Version")?;
    if observed_version != expected_version {
        bail!("Debian artifact version is {observed_version}, expected {expected_version}")
    }
    Ok(())
}

fn dpkg_deb_field(artifact: &Path, field: &str) -> Result<String> {
    let output = Command::new("/usr/bin/dpkg-deb")
        .args(["--field"])
        .arg(artifact)
        .arg(field)
        .output()
        .with_context(|| format!("cannot inspect Debian artifact field {field}"))?;
    if !output.status.success() {
        bail!("dpkg-deb could not inspect {field}")
    }
    let value = String::from_utf8(output.stdout)?.trim().to_owned();
    if value.is_empty() {
        bail!("Debian artifact has no {field}")
    }
    Ok(value)
}

fn run_apt<const N: usize>(arguments: [&str; N], local_artifact: Option<&Path>) -> Result<()> {
    let mut command = Command::new("/usr/bin/apt-get");
    command
        .env("DEBIAN_FRONTEND", "noninteractive")
        .args(arguments);
    if let Some(path) = local_artifact {
        command.arg(path);
    }
    let status = command.status().context("cannot start apt-get")?;
    if !status.success() {
        bail!("apt-get component operation failed with {status}")
    }
    Ok(())
}

fn install_rime_archive(artifact: &Path, epoch: u64) -> Result<()> {
    let destination = Path::new(INSTALL_ROOT)
        .join("rime_ice")
        .join(epoch.to_string());
    if destination.is_dir() {
        if verify_rime_directory(&destination, epoch).is_ok() {
            replace_symlink(&destination, Path::new(RIME_LINK))?;
            return Ok(());
        }
        fs::remove_dir_all(&destination)?;
    }
    let staging = destination.with_extension(format!("staging-{}", std::process::id()));
    fs::create_dir_all(&staging)?;
    let result = extract_rime_archive(artifact, &staging).and_then(|()| {
        let marker = staging.join(".air-rime-data");
        let marker_value = RimeMarker {
            schema: 1,
            manifest_version: epoch,
            tree_sha256: directory_sha256(&staging)?,
        };
        fs::write(&marker, serde_json::to_vec_pretty(&marker_value)?)?;
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o644))?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&staging, &destination)?;
        replace_symlink(&destination, Path::new(RIME_LINK))
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn extract_executable(artifact: &Path, member: &str, destination: &Path) -> Result<()> {
    let decoder = GzDecoder::new(File::open(artifact)?);
    let mut archive = Archive::new(decoder);
    let requested = Path::new(member);
    let mut entries = 0usize;
    for entry in archive.entries()? {
        let mut entry = entry?;
        entries += 1;
        if entries > MAX_ARCHIVE_ENTRIES {
            bail!("executable archive exceeds the entry limit")
        }
        if entry.path()?.as_ref() != requested {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            bail!("requested executable archive member is not a regular file")
        }
        if entry.header().size()? > MAX_ARCHIVE_BYTES {
            bail!("requested executable archive member is too large")
        }
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(destination)?;
        std::io::copy(&mut entry, &mut output)?;
        output.set_permissions(fs::Permissions::from_mode(0o755))?;
        output.sync_all()?;
        return Ok(());
    }
    bail!("requested executable member was not found in the verified archive")
}

fn extract_rime_archive(artifact: &Path, destination: &Path) -> Result<()> {
    let decoder = GzDecoder::new(File::open(artifact)?);
    let mut archive = Archive::new(decoder);
    let mut entries = 0usize;
    let mut total = 0u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        entries += 1;
        if entries > MAX_ARCHIVE_ENTRIES {
            bail!("Rime archive exceeds the entry limit")
        }
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            bail!("Rime archive contains a link or special file")
        }
        let original = entry.path()?.into_owned();
        let relative = strip_archive_root(&original)?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let output = destination.join(relative);
        if kind.is_dir() {
            fs::create_dir_all(&output)?;
            fs::set_permissions(&output, fs::Permissions::from_mode(0o755))?;
            continue;
        }
        let size = entry.header().size()?;
        total = total
            .checked_add(size)
            .context("Rime archive size overflow")?;
        if total > MAX_ARCHIVE_BYTES {
            bail!("Rime archive exceeds the expanded size limit")
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&output)?;
        std::io::copy(&mut entry, &mut file)?;
        file.set_permissions(fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

fn strip_archive_root(path: &Path) -> Result<PathBuf> {
    let mut components = path.components();
    match components.next() {
        Some(Component::Normal(_)) => {}
        _ => bail!("Rime archive has an invalid root path"),
    }
    let mut result = PathBuf::new();
    for component in components {
        match component {
            Component::Normal(value) => result.push(value),
            _ => bail!("Rime archive contains a path outside its root"),
        }
    }
    Ok(result)
}

fn rollback_journal(journal: &ComponentJournal, recipe: &InstallRecipe) -> Result<()> {
    match recipe {
        InstallRecipe::DebianPackage { package } => {
            if let Some(previous) = &journal.previous_artifact {
                run_apt(["install", "-y", "--no-install-recommends"], Some(previous))?;
            } else if journal.before_version.is_none() {
                run_apt(["remove", "-y", package], None)?;
            } else {
                bail!("previous Debian artifact is unavailable for rollback")
            }
        }
        InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. } => {
            let link = Path::new("/usr/local/bin").join(command);
            restore_link(&link, journal.before_link.as_deref())?;
        }
        InstallRecipe::RimeData => {
            restore_link(Path::new(RIME_LINK), journal.before_link.as_deref())?;
        }
    }
    Ok(())
}

fn restore_link(link: &Path, target: Option<&Path>) -> Result<()> {
    if let Some(target) = target {
        replace_symlink(target, link)
    } else {
        match fs::symlink_metadata(link) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                fs::remove_file(link).map_err(Into::into)
            }
            Ok(_) => bail!("refusing to remove a non-symlink during rollback"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

fn replace_symlink(target: &Path, link: &Path) -> Result<()> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::symlink_metadata(link) {
        Ok(metadata) if !metadata.file_type().is_symlink() => {
            bail!("refusing to replace non-symlink path {}", link.display())
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let temporary = link.with_extension(format!("air-new-{}", std::process::id()));
    symlink(target, &temporary)?;
    fs::rename(temporary, link)?;
    Ok(())
}

fn active_link(recipe: &InstallRecipe) -> Result<Option<PathBuf>> {
    let link = match recipe {
        InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. } => {
            Path::new("/usr/local/bin").join(command)
        }
        InstallRecipe::RimeData => PathBuf::from(RIME_LINK),
        InstallRecipe::DebianPackage { .. } => return Ok(None),
    };
    match fs::symlink_metadata(&link) {
        Ok(metadata) if metadata.file_type().is_symlink() => Ok(Some(fs::read_link(link)?)),
        Ok(_) => bail!("managed activation path exists but is not a symlink"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn observed_version(id: &str, component: &ManifestComponent, epoch: u64) -> Result<Option<String>> {
    let recipe = match &component.install {
        Some(recipe) => recipe,
        None => return Ok(None),
    };
    match recipe {
        InstallRecipe::DebianPackage { package } => installed_package_version(package),
        InstallRecipe::Executable { command } => {
            let expected_path = Path::new(INSTALL_ROOT)
                .join(id)
                .join(epoch.to_string())
                .join(command);
            let link = Path::new("/usr/local/bin").join(command);
            if fs::read_link(&link).ok().as_deref() != Some(expected_path.as_path())
                || !expected_path.is_file()
                || verify_file_hash(component, &expected_path).is_err()
            {
                return Ok(None);
            }
            Ok(Some(pinned_version(component)?))
        }
        InstallRecipe::ExecutableTarGz { command, .. } => {
            let expected_path = Path::new(INSTALL_ROOT)
                .join(id)
                .join(epoch.to_string())
                .join(command);
            let link = Path::new("/usr/local/bin").join(command);
            let journal = latest_journal(id)?;
            let expected_hash = journal.as_ref().and_then(|value| {
                (value.manifest_version == epoch)
                    .then_some(value.installed_sha256.as_deref())
                    .flatten()
            });
            if fs::read_link(&link).ok().as_deref() != Some(expected_path.as_path())
                || !expected_path.is_file()
                || expected_hash.is_none()
                || file_sha256(&expected_path).ok().as_deref() != expected_hash
            {
                return Ok(None);
            }
            Ok(Some(pinned_version(component)?))
        }
        InstallRecipe::RimeData => {
            let expected = Path::new(INSTALL_ROOT)
                .join("rime_ice")
                .join(epoch.to_string());
            let valid = fs::read_link(RIME_LINK).ok().as_deref() == Some(expected.as_path())
                && verify_rime_directory(&expected, epoch).is_ok();
            Ok(valid.then(|| pinned_version(component)).transpose()?)
        }
    }
}

fn installed_package_version(package: &str) -> Result<Option<String>> {
    let output = Command::new("/usr/bin/dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}", package])
        .output()
        .with_context(|| format!("cannot inspect package {package}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let value = String::from_utf8_lossy(&output.stdout);
    let Some((status, version)) = value.trim().split_once('\t') else {
        return Ok(None);
    };
    Ok((status == "ii ").then(|| version.to_owned()))
}

fn installed_payload_hash(id: &str, recipe: &InstallRecipe, epoch: u64) -> Result<Option<String>> {
    match recipe {
        InstallRecipe::Executable { command } | InstallRecipe::ExecutableTarGz { command, .. } => {
            Ok(Some(file_sha256(
                &Path::new(INSTALL_ROOT)
                    .join(id)
                    .join(epoch.to_string())
                    .join(command),
            )?))
        }
        InstallRecipe::DebianPackage { .. } | InstallRecipe::RimeData => Ok(None),
    }
}

fn file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

fn verify_rime_directory(path: &Path, epoch: u64) -> Result<()> {
    let marker_path = path.join(".air-rime-data");
    let marker: RimeMarker = serde_json::from_slice(&fs::read(&marker_path)?)?;
    if marker.schema != 1 || marker.manifest_version != epoch {
        bail!("Rime data marker does not match the active manifest")
    }
    let actual = directory_sha256(path)?;
    if actual != marker.tree_sha256 {
        bail!("Rime data tree hash mismatch")
    }
    Ok(())
}

fn directory_sha256(root: &Path) -> Result<String> {
    fn collect(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, String>) -> Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                bail!("managed data tree contains a symlink")
            }
            if file_type.is_dir() {
                collect(root, &path, files)?;
            } else if file_type.is_file() && entry.file_name() != ".air-rime-data" {
                files.insert(path.strip_prefix(root)?.to_path_buf(), file_sha256(&path)?);
            }
        }
        Ok(())
    }

    let mut files = BTreeMap::new();
    collect(root, root, &mut files)?;
    let mut hasher = Sha256::new();
    for (path, hash) in files {
        let path = path.to_string_lossy();
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(hash.as_bytes());
    }
    Ok(hex::encode(hasher.finalize()))
}

fn pinned_version(component: &ManifestComponent) -> Result<String> {
    component
        .version
        .clone()
        .or_else(|| component.commit.clone())
        .context("component has no pinned version")
}

fn persist_journal(journal: &ComponentJournal) -> Result<()> {
    fs::create_dir_all(JOURNAL_DIRECTORY)?;
    fs::set_permissions(JOURNAL_DIRECTORY, fs::Permissions::from_mode(0o700))?;
    let path = journal_path(&journal.component_id, journal.manifest_version);
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec_pretty(journal)?)?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn journal_path(id: &str, epoch: u64) -> PathBuf {
    Path::new(JOURNAL_DIRECTORY).join(format!("component-{id}-{epoch}.json"))
}

fn latest_journal(id: &str) -> Result<Option<ComponentJournal>> {
    let entries = match fs::read_dir(JOURNAL_DIRECTORY) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let prefix = format!("component-{id}-");
    let path = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let epoch = name
                .strip_prefix(&prefix)?
                .strip_suffix(".json")?
                .parse::<u64>()
                .ok()?;
            Some((epoch, entry.path()))
        })
        .max_by_key(|(epoch, _)| *epoch)
        .map(|(_, path)| path);
    path.map(|path| {
        serde_json::from_slice(&fs::read(&path)?).context("component journal is invalid")
    })
    .transpose()
}

fn manifest_id(component_id: ComponentId) -> Option<&'static str> {
    match component_id {
        ComponentId::ChatgptDesktop => Some("chatgpt_desktop"),
        ComponentId::CodexCli => Some("codex_cli"),
        ComponentId::ClaudeDesktop => Some("claude_desktop"),
        ComponentId::ClaudeCode => Some("claude_code"),
        ComponentId::CcSwitch => Some("cc_switch"),
        ComponentId::HappyInfinimesh => Some("happy_infinimesh"),
        ComponentId::V2raya => Some("v2raya"),
        ComponentId::V2rayCore => Some("v2ray_core"),
        ComponentId::RimeIce => Some("rime_ice"),
        ComponentId::Rustdesk => Some("rustdesk"),
        ComponentId::UbuntuPackages | ComponentId::AirPackages | ComponentId::Openvpn => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_mapping_is_closed() {
        assert_eq!(manifest_id(ComponentId::CodexCli), Some("codex_cli"));
        assert_eq!(manifest_id(ComponentId::V2rayCore), Some("v2ray_core"));
        assert_eq!(manifest_id(ComponentId::UbuntuPackages), None);
    }

    #[test]
    fn archive_paths_cannot_escape_the_selected_root() {
        assert_eq!(
            strip_archive_root(Path::new("rime-ice/default.yaml")).unwrap(),
            PathBuf::from("default.yaml")
        );
        assert!(strip_archive_root(Path::new("../etc/passwd")).is_err());
        assert!(strip_archive_root(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn public_key_accepts_raw_or_base64_only() {
        let raw = [9_u8; 32];
        assert_eq!(decode_public_key(&raw).unwrap(), raw);
        assert_eq!(
            decode_public_key(BASE64.encode(raw).as_bytes()).unwrap(),
            raw
        );
        assert!(decode_public_key(b"short").is_err());
    }
}
