use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const SYSTEM_RIME_DATA: &str = "/usr/share/infinimesh-air/rime-data";
const MARKER: &str = ".infinimesh-air-base.json";
const PATCH_FILE: &str = "ibus_rime.custom.yaml";
const MAX_BACKUPS: usize = 3;
const MAX_FILES: usize = 20_000;

const MANAGED_PATCHES: [(&str, ManagedPatchValue); 3] = [
    ("style/inline_preedit", ManagedPatchValue::Boolean(true)),
    (
        "style/preedit_style",
        ManagedPatchValue::String("composition"),
    ),
    ("style/cursor_type", ManagedPatchValue::String("insert")),
];

#[derive(Debug, Clone, Copy)]
enum ManagedPatchValue {
    Boolean(bool),
    String(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingConfigPolicy {
    Preserve,
    Replace,
}

#[derive(Debug, Serialize)]
pub struct DeploymentOutcome {
    pub schema: u32,
    pub preserved_local_files: Vec<String>,
    pub replaced_local_files: Vec<String>,
    pub patch_verified: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ManagedFiles {
    schema: u32,
    files: BTreeMap<PathBuf, String>,
    #[serde(default)]
    preserved: BTreeMap<PathBuf, String>,
}

pub fn deploy(policy: ExistingConfigPolicy) -> Result<DeploymentOutcome> {
    let source = Path::new(SYSTEM_RIME_DATA);
    if !source.is_dir() {
        bail!("verified Rime Ice system data is not installed")
    }
    let destination = user_rime_directory()?;
    fs::create_dir_all(&destination)?;
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o700))?;
    let marker_path = destination.join(MARKER);
    let previous = load_marker(&marker_path)?;
    let source_files = collect_files(source)?;
    let mut managed = ManagedFiles {
        schema: 2,
        files: BTreeMap::new(),
        preserved: BTreeMap::new(),
    };
    let mut conflicts = BTreeMap::new();
    for (relative, source_hash) in &source_files {
        let current_hash = file_hash_optional(&destination.join(relative))?;
        let may_replace = current_hash.is_none()
            || current_hash.as_ref() == Some(source_hash)
            || previous
                .files
                .get(relative)
                .is_some_and(|old_hash| current_hash.as_ref() == Some(old_hash));
        if !may_replace {
            conflicts.insert(
                relative.clone(),
                current_hash.context("Rime conflict disappeared during inspection")?,
            );
        }
    }

    let patch_path = destination.join(PATCH_FILE);
    let patch_before = fs::read(&patch_path).ok();
    let patch_after = merge_patch_bytes(patch_before.as_deref())?;
    let base_changes = source_files.iter().any(|(relative, source_hash)| {
        let differs = file_hash_optional(&destination.join(relative))
            .ok()
            .flatten()
            .as_ref()
            != Some(source_hash);
        differs && (policy == ExistingConfigPolicy::Replace || !conflicts.contains_key(relative))
    }) || previous
        .files
        .keys()
        .any(|relative| !source_files.contains_key(relative));
    if base_changes || patch_before.as_deref() != Some(patch_after.as_slice()) {
        backup_rime_directory(&destination)?;
    }

    for (relative, source_hash) in &source_files {
        let source_path = source.join(relative);
        let destination_path = destination.join(relative);
        let current_hash = file_hash_optional(&destination_path)?;
        if policy == ExistingConfigPolicy::Preserve
            && let Some(preserved_hash) = conflicts.get(relative)
        {
            managed
                .preserved
                .insert(relative.clone(), preserved_hash.clone());
            continue;
        }
        if current_hash.as_ref() != Some(source_hash) {
            copy_private_atomic(&source_path, &destination_path)?;
        }
        managed.files.insert(relative.clone(), source_hash.clone());
    }

    for (relative, previous_hash) in &previous.files {
        if source_files.contains_key(relative) {
            continue;
        }
        let path = destination.join(relative);
        if file_hash_optional(&path)?.as_ref() == Some(previous_hash) {
            fs::remove_file(path)?;
        }
    }

    if patch_before.as_deref() != Some(patch_after.as_slice()) {
        write_private_atomic(&patch_path, &patch_after)?;
    }
    write_private_atomic(&marker_path, &serde_json::to_vec_pretty(&managed)?)?;
    append_rime_input_source()?;
    run_rime_deployer(&destination)?;
    verify_deployed_patch(&destination.join("build/ibus_rime.yaml"))?;
    restart_ibus()?;
    Ok(DeploymentOutcome {
        schema: 1,
        preserved_local_files: if policy == ExistingConfigPolicy::Preserve {
            conflicts
                .keys()
                .map(|path| path.display().to_string())
                .collect()
        } else {
            Vec::new()
        },
        replaced_local_files: if policy == ExistingConfigPolicy::Replace {
            conflicts
                .keys()
                .map(|path| path.display().to_string())
                .collect()
        } else {
            Vec::new()
        },
        patch_verified: true,
    })
}

fn merge_patch_bytes(existing: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut document = match existing {
        Some(bytes) => serde_yaml::from_slice::<Value>(bytes)
            .context("existing ibus_rime.custom.yaml is not valid YAML")?,
        None => Value::Mapping(Mapping::new()),
    };
    let root = document
        .as_mapping_mut()
        .context("ibus_rime.custom.yaml must contain a YAML mapping")?;
    let patch_key = Value::String("patch".into());
    if !root.contains_key(&patch_key) {
        root.insert(patch_key.clone(), Value::Mapping(Mapping::new()));
    }
    let patch = root
        .get_mut(&patch_key)
        .and_then(Value::as_mapping_mut)
        .context("ibus_rime.custom.yaml patch must be a YAML mapping")?;
    for (path, value) in MANAGED_PATCHES {
        patch.insert(Value::String(path.into()), value.into_yaml());
    }
    serde_yaml::to_string(&document)
        .map(String::into_bytes)
        .context("cannot serialize the managed Rime patch")
}

impl ManagedPatchValue {
    fn into_yaml(self) -> Value {
        match self {
            Self::Boolean(value) => Value::Bool(value),
            Self::String(value) => Value::String(value.into()),
        }
    }
}

fn append_rime_input_source() -> Result<()> {
    let output = Command::new("/usr/bin/gsettings")
        .args(["get", "org.gnome.desktop.input-sources", "sources"])
        .output()
        .context("cannot read GNOME input sources through GSettings")?;
    if !output.status.success() {
        bail!("GSettings could not read GNOME input sources")
    }
    let mut sources = parse_input_sources(&String::from_utf8(output.stdout)?)?;
    if sources
        .iter()
        .any(|(kind, name)| kind == "ibus" && name == "rime")
    {
        return Ok(());
    }
    sources.push(("ibus".into(), "rime".into()));
    let value = format_input_sources(&sources);
    let status = Command::new("/usr/bin/gsettings")
        .args(["set", "org.gnome.desktop.input-sources", "sources", &value])
        .status()
        .context("cannot update GNOME input sources through GSettings")?;
    if !status.success() {
        bail!("GSettings could not add the Rime input source")
    }
    Ok(())
}

fn parse_input_sources(value: &str) -> Result<Vec<(String, String)>> {
    let mut parser = InputSourceParser::new(value);
    parser.parse()
}

fn format_input_sources(sources: &[(String, String)]) -> String {
    let values = sources
        .iter()
        .map(|(kind, name)| format!("('{}', '{}')", escape_variant(kind), escape_variant(name)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn escape_variant(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

struct InputSourceParser<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> InputSourceParser<'a> {
    fn new(value: &'a str) -> Self {
        let value = value.trim();
        let value = value.strip_prefix("@a(ss)").map(str::trim).unwrap_or(value);
        Self {
            bytes: value.as_bytes(),
            offset: 0,
        }
    }

    fn parse(&mut self) -> Result<Vec<(String, String)>> {
        self.expect(b'[')?;
        let mut sources = Vec::new();
        self.whitespace();
        while self.peek() != Some(b']') {
            self.expect(b'(')?;
            let kind = self.string()?;
            self.expect(b',')?;
            let name = self.string()?;
            self.expect(b')')?;
            sources.push((kind, name));
            self.whitespace();
            if self.peek() == Some(b',') {
                self.offset += 1;
                self.whitespace();
            } else {
                break;
            }
        }
        self.expect(b']')?;
        self.whitespace();
        if self.offset != self.bytes.len() {
            bail!("GNOME input source value contains trailing data")
        }
        Ok(sources)
    }

    fn string(&mut self) -> Result<String> {
        self.whitespace();
        self.expect(b'\'')?;
        let mut output = Vec::new();
        while let Some(byte) = self.peek() {
            self.offset += 1;
            match byte {
                b'\'' => return String::from_utf8(output).context("input source is not UTF-8"),
                b'\\' => {
                    let escaped = self
                        .peek()
                        .context("input source has an incomplete escape")?;
                    self.offset += 1;
                    if !matches!(escaped, b'\\' | b'\'') {
                        bail!("input source uses an unsupported escape")
                    }
                    output.push(escaped);
                }
                _ => output.push(byte),
            }
        }
        bail!("input source string is not terminated")
    }

    fn expect(&mut self, expected: u8) -> Result<()> {
        self.whitespace();
        if self.peek() != Some(expected) {
            bail!("GNOME input source value has invalid GVariant syntax")
        }
        self.offset += 1;
        Ok(())
    }

    fn whitespace(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.offset += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.offset).copied()
    }
}

fn run_rime_deployer(destination: &Path) -> Result<()> {
    let build = destination.join("build");
    fs::create_dir_all(&build)?;
    let status = Command::new("/usr/bin/rime_deployer")
        .arg("--build")
        .arg(destination)
        .arg("/usr/share/rime-data")
        .arg(&build)
        .status()
        .context("cannot start the Rime deployer")?;
    if !status.success() {
        bail!("Rime deployment failed with {status}")
    }
    Ok(())
}

fn restart_ibus() -> Result<()> {
    let status = Command::new("/usr/bin/ibus")
        .arg("restart")
        .status()
        .context("cannot restart IBus after Rime deployment")?;
    if !status.success() {
        bail!("IBus restart failed with {status}; log out and back in to activate Rime")
    }
    Ok(())
}

fn verify_deployed_patch(path: &Path) -> Result<()> {
    let document: Value = serde_yaml::from_slice(
        &fs::read(path)
            .with_context(|| format!("cannot read deployed Rime state {}", path.display()))?,
    )
    .context("deployed ibus_rime.yaml is invalid")?;
    let root = document
        .as_mapping()
        .context("deployed ibus_rime.yaml must contain a mapping")?;
    let style = root
        .get(Value::String("style".into()))
        .and_then(Value::as_mapping)
        .context("deployed ibus_rime.yaml has no style mapping")?;
    for (path, expected) in MANAGED_PATCHES {
        let key = path
            .strip_prefix("style/")
            .context("managed Rime patch path is invalid")?;
        let actual = style.get(Value::String(key.into()));
        if actual != Some(&expected.into_yaml()) {
            bail!("deployed Rime value does not match {path}")
        }
    }
    Ok(())
}

fn backup_rime_directory(source: &Path) -> Result<()> {
    if fs::read_dir(source)?.next().is_none() {
        return Ok(());
    }
    let data_root = user_data_directory()?;
    let backup_root = data_root.join("backups/rime");
    fs::create_dir_all(&backup_root)?;
    fs::set_permissions(&backup_root, fs::Permissions::from_mode(0o700))?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let destination = backup_root.join(format!("{timestamp}-{}", std::process::id()));
    copy_directory_bounded(source, &destination)?;
    retain_latest_backups(&backup_root)
}

fn user_data_directory() -> Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("HOME and XDG_DATA_HOME are unavailable")?;
    Ok(base.join("infinimesh-air"))
}

fn copy_directory_bounded(source: &Path, destination: &Path) -> Result<()> {
    fn visit(source: &Path, destination: &Path, files: &mut usize) -> Result<()> {
        fs::create_dir_all(destination)?;
        fs::set_permissions(destination, fs::Permissions::from_mode(0o700))?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                bail!("Rime backup refuses symbolic links")
            }
            let target = destination.join(entry.file_name());
            if kind.is_dir() {
                visit(&entry.path(), &target, files)?;
            } else if kind.is_file() {
                *files += 1;
                if *files > MAX_FILES {
                    bail!("Rime backup exceeds the managed file limit")
                }
                fs::copy(entry.path(), &target)?;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o600))?;
            }
        }
        Ok(())
    }
    visit(source, destination, &mut 0)
}

fn retain_latest_backups(root: &Path) -> Result<()> {
    let mut backups = fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .collect::<Vec<_>>();
    backups.sort_by_key(|entry| entry.file_name());
    let remove_count = backups.len().saturating_sub(MAX_BACKUPS);
    for entry in backups.into_iter().take(remove_count) {
        fs::remove_dir_all(entry.path())?;
    }
    Ok(())
}

fn user_rime_directory() -> Result<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("HOME and XDG_CONFIG_HOME are unavailable")?;
    Ok(base.join("ibus/rime"))
}

fn load_marker(path: &Path) -> Result<ManagedFiles> {
    match fs::read(path) {
        Ok(bytes) => {
            let marker: ManagedFiles =
                serde_json::from_slice(&bytes).context("Air Rime marker is invalid")?;
            if !matches!(marker.schema, 1 | 2) {
                bail!("Air Rime marker schema is unsupported")
            }
            for relative in marker.files.keys() {
                validate_relative(relative)?;
            }
            for relative in marker.preserved.keys() {
                validate_relative(relative)?;
            }
            Ok(marker)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ManagedFiles {
            schema: 2,
            ..Default::default()
        }),
        Err(error) => Err(error.into()),
    }
}

fn collect_files(root: &Path) -> Result<BTreeMap<PathBuf, String>> {
    fn visit(root: &Path, directory: &Path, output: &mut BTreeMap<PathBuf, String>) -> Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let metadata = entry.file_type()?;
            let path = entry.path();
            if metadata.is_symlink() {
                bail!("Rime data contains an unexpected symlink")
            }
            if metadata.is_dir() {
                visit(root, &path, output)?;
                continue;
            }
            if !metadata.is_file() || entry.file_name() == ".air-rime-data" {
                continue;
            }
            let relative = path.strip_prefix(root)?.to_path_buf();
            validate_relative(&relative)?;
            output.insert(relative, file_hash(&path)?);
            if output.len() > MAX_FILES {
                bail!("Rime data exceeds the managed file limit")
            }
        }
        Ok(())
    }

    let mut files = BTreeMap::new();
    visit(root, root, &mut files)?;
    Ok(files)
}

fn validate_relative(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        bail!("Rime data path is not relative and normalized")
    }
    Ok(())
}

fn file_hash_optional(path: &Path) -> Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(hex::encode(Sha256::digest(bytes)))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn file_hash(path: &Path) -> Result<String> {
    Ok(hex::encode(Sha256::digest(fs::read(path)?)))
}

fn copy_private_atomic(source: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().context("Rime file has no parent")?;
    fs::create_dir_all(parent)?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    let temporary = destination.with_extension(format!("air-new-{}", std::process::id()));
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    output.set_permissions(fs::Permissions::from_mode(0o600))?;
    output.write_all(&fs::read(source)?)?;
    output.sync_all()?;
    fs::rename(temporary, destination)?;
    Ok(())
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    output.set_permissions(fs::Permissions::from_mode(0o600))?;
    output.write_all(bytes)?;
    output.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_paths_must_remain_relative() {
        assert!(validate_relative(Path::new("opencc/emoji.json")).is_ok());
        assert!(validate_relative(Path::new("../user.yaml")).is_err());
        assert!(validate_relative(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn managed_yaml_merge_preserves_unrelated_semantic_values() {
        let existing = br#"
custom: keep-me
patch:
  unrelated/value: 42
  style/inline_preedit: false
"#;
        let merged = merge_patch_bytes(Some(existing)).unwrap();
        let value: Value = serde_yaml::from_slice(&merged).unwrap();
        let root = value.as_mapping().unwrap();
        assert_eq!(
            root.get(Value::String("custom".into())),
            Some(&Value::String("keep-me".into()))
        );
        let patch = root
            .get(Value::String("patch".into()))
            .unwrap()
            .as_mapping()
            .unwrap();
        assert_eq!(
            patch.get(Value::String("unrelated/value".into())),
            Some(&Value::Number(42.into()))
        );
        assert_eq!(
            patch.get(Value::String("style/inline_preedit".into())),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            patch.get(Value::String("style/preedit_style".into())),
            Some(&Value::String("composition".into()))
        );
        assert_eq!(
            patch.get(Value::String("style/cursor_type".into())),
            Some(&Value::String("insert".into()))
        );
    }

    #[test]
    fn managed_marker_accepts_legacy_schema_without_preserved_files() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join(MARKER);
        fs::write(&marker, br#"{"schema":1,"files":{}}"#).unwrap();
        let loaded = load_marker(&marker).unwrap();
        assert!(loaded.files.is_empty());
        assert!(loaded.preserved.is_empty());
    }

    #[test]
    fn invalid_yaml_is_rejected_without_a_replacement_value() {
        assert!(merge_patch_bytes(Some(b"patch: [unterminated")).is_err());
    }

    #[test]
    fn gvariant_input_sources_round_trip_and_preserve_existing_layouts() {
        let parsed = parse_input_sources("[('xkb', 'us'), ('ibus', 'typing-booster')]").unwrap();
        assert_eq!(
            parsed,
            vec![
                ("xkb".into(), "us".into()),
                ("ibus".into(), "typing-booster".into())
            ]
        );
        assert_eq!(
            format_input_sources(&parsed),
            "[('xkb', 'us'), ('ibus', 'typing-booster')]"
        );
        assert!(parse_input_sources("@a(ss) []").unwrap().is_empty());
        assert!(parse_input_sources("[('xkb', 'us'), garbage]").is_err());
    }

    #[test]
    fn deployed_patch_verification_checks_all_three_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ibus_rime.yaml");
        fs::write(
            &path,
            br#"
style:
  inline_preedit: true
  preedit_style: composition
  cursor_type: insert
"#,
        )
        .unwrap();
        assert!(verify_deployed_patch(&path).is_ok());

        fs::write(
            &path,
            br#"
style:
  inline_preedit: false
  preedit_style: composition
  cursor_type: insert
"#,
        )
        .unwrap();
        assert!(verify_deployed_patch(&path).is_err());
    }

    #[test]
    fn backup_retention_keeps_only_the_latest_three_directories() {
        let root = tempfile::tempdir().unwrap();
        for name in ["001", "002", "003", "004", "005"] {
            fs::create_dir(root.path().join(name)).unwrap();
        }
        retain_latest_backups(root.path()).unwrap();
        let mut names = fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["003", "004", "005"]);
    }
}
