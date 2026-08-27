use anyhow::{Context, Result, bail};
use nix::unistd::{Uid, User};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const NMCLI: &str = "/usr/bin/nmcli";
const NFT: &str = "/usr/sbin/nft";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const RUNTIME_DIRECTORY: &str = "/run/infinimesh-air-sysd";
const TRANSACTION_DIRECTORY: &str = "/var/lib/infinimesh-air/network/transactions";
const ACTIVE_TRANSACTION_PATH: &str = "/var/lib/infinimesh-air/network/active.json";
const AIR_NFT_FAMILY: &str = "inet";
const AIR_NFT_TABLE: &str = "infinimesh_air";
const MAX_PROFILE_BYTES: usize = 1024 * 1024;
const MAX_TRANSACTION_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum NetworkMode {
    OpenvpnOverV2raya,
    V2rayaTransparent,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TransactionStatus {
    PendingConfirmation,
    Confirmed,
    RolledBack,
    RollbackFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RollbackPlan {
    #[serde(default)]
    deactivate_connection_uuids: Vec<String>,
    #[serde(default)]
    reactivate_connection_uuids: Vec<String>,
    delete_air_nft_table: bool,
    stop_v2raya: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct NetworkTransaction {
    schema: u32,
    id: String,
    owner_uid: u32,
    mode: NetworkMode,
    status: TransactionStatus,
    created_at_unix: u64,
    updated_at_unix: u64,
    rollback_deadline_unix: u64,
    rollback: RollbackPlan,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ActiveTransaction {
    schema: u32,
    transaction_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NetworkState {
    pub schema: u32,
    pub backend_ready: bool,
    pub mode: &'static str,
    pub transaction_id: Option<String>,
    pub owner_uid: Option<u32>,
    pub status: &'static str,
    pub rollback_deadline_unix: Option<u64>,
    pub verified: bool,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct ImportedOpenVpnProfile {
    pub schema: u32,
    pub connection_id: String,
    pub name: String,
    pub owner_uid: u32,
    pub managed_by_air: bool,
}

pub fn import_backend_ready() -> bool {
    Path::new(NMCLI).is_file() && Path::new(RUNTIME_DIRECTORY).is_dir()
}

pub fn backend_ready() -> bool {
    import_backend_ready()
        && Path::new(NFT).is_file()
        && Path::new(SYSTEMCTL).is_file()
        && Path::new("/usr/share/infinimesh-air/network/v2raya-adapter.json").is_file()
}

pub fn state() -> Result<NetworkState> {
    state_from_paths(
        Path::new(ACTIVE_TRANSACTION_PATH),
        Path::new(TRANSACTION_DIRECTORY),
        true,
    )
}

pub fn restore_snapshot(snapshot_id: &str, owner_uid: u32) -> Result<NetworkState> {
    restore(snapshot_id, Some(owner_uid), false)?;
    state()
}

pub fn rollback_unattended(snapshot_id: &str) -> Result<()> {
    restore(snapshot_id, None, true)
}

pub fn import_openvpn(
    profile_contents: &[u8],
    profile_name: &str,
    owner_uid: u32,
) -> Result<ImportedOpenVpnProfile> {
    if !import_backend_ready() {
        bail!("NetworkManager OpenVPN import backend is unavailable")
    }
    validate_profile_name(profile_name)?;
    validate_openvpn_profile(profile_contents)?;
    let owner = User::from_uid(Uid::from_raw(owner_uid))?
        .context("registered Air owner has no local Unix account")?;
    let before = connection_uuids()?;
    let temporary = TemporaryProfile::create(profile_contents)?;
    let import_status = Command::new(NMCLI)
        .args(["connection", "import", "type", "openvpn", "file"])
        .arg(temporary.path())
        .status()
        .context("cannot start NetworkManager OpenVPN import")?;
    if !import_status.success() {
        bail!("NetworkManager rejected the OpenVPN profile")
    }

    let after = connection_uuids()?;
    let added = after.difference(&before).cloned().collect::<Vec<_>>();
    if added.len() != 1 {
        for uuid in added {
            let _ = delete_connection(&uuid);
        }
        bail!("cannot uniquely identify the imported NetworkManager connection")
    }
    let uuid = &added[0];
    let result = configure_imported_connection(uuid, profile_name, &owner.name)
        .and_then(|()| verify_imported_connection(uuid, profile_name, &owner.name));
    if let Err(error) = result {
        let rollback = delete_connection(uuid);
        return Err(match rollback {
            Ok(()) => error.context("OpenVPN import failed; imported connection was removed"),
            Err(rollback_error) => error.context(format!(
                "OpenVPN import failed and connection cleanup also failed: {rollback_error}"
            )),
        });
    }

    Ok(ImportedOpenVpnProfile {
        schema: 1,
        connection_id: uuid.clone(),
        name: profile_name.into(),
        owner_uid,
        managed_by_air: true,
    })
}

fn validate_profile_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 64
        || name.trim() != name
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'.' | b'_' | b'-'))
    {
        bail!("OpenVPN profile name must be 1-64 safe ASCII characters")
    }
    Ok(())
}

fn validate_openvpn_profile(contents: &[u8]) -> Result<()> {
    if contents.is_empty() || contents.len() > MAX_PROFILE_BYTES || contents.contains(&0) {
        bail!("OpenVPN profile must be non-empty, NUL-free and no larger than 1 MiB")
    }
    let text = std::str::from_utf8(contents).context("OpenVPN profile must be UTF-8 text")?;
    let forbidden = [
        "up",
        "down",
        "route-up",
        "route-pre-down",
        "ipchange",
        "learn-address",
        "client-connect",
        "client-disconnect",
        "auth-user-pass-verify",
        "tls-verify",
        "plugin",
        "management",
        "management-client",
        "management-external-key",
        "script-security",
        "log",
        "log-append",
        "status",
        "writepid",
        "daemon",
        "chroot",
        "setenv",
    ];
    let external_files = [
        "ca",
        "cert",
        "key",
        "dh",
        "tls-auth",
        "tls-crypt",
        "pkcs12",
        "secret",
        "crl-verify",
    ];
    let mut inline_block: Option<String> = None;
    let mut has_client = false;
    let mut has_remote = false;
    let mut has_tun = false;

    for line in text.lines() {
        let line = line.trim();
        if let Some(tag) = inline_block.as_deref() {
            if line.eq_ignore_ascii_case(&format!("</{tag}>")) {
                inline_block = None;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(tag) = line
            .strip_prefix('<')
            .and_then(|line| line.strip_suffix('>'))
        {
            if tag.starts_with('/')
                || tag.is_empty()
                || !tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                bail!("OpenVPN profile contains an invalid inline block")
            }
            inline_block = Some(tag.to_ascii_lowercase());
            continue;
        }
        let mut fields = line.split_ascii_whitespace();
        let directive = fields
            .next()
            .context("OpenVPN profile contains an empty directive")?
            .trim_start_matches("--")
            .to_ascii_lowercase();
        let arguments = fields.collect::<Vec<_>>();
        if forbidden.contains(&directive.as_str()) {
            bail!("OpenVPN profile contains a forbidden active directive: {directive}")
        }
        if external_files.contains(&directive.as_str()) && !arguments.is_empty() {
            bail!("OpenVPN profile must use an inline block for {directive}")
        }
        if directive == "auth-user-pass" && !arguments.is_empty() {
            bail!("OpenVPN auth-user-pass credentials must be entered through NetworkManager")
        }
        has_client |= matches!(directive.as_str(), "client" | "tls-client");
        has_remote |= directive == "remote" && !arguments.is_empty();
        has_tun |= directive == "dev" && arguments.first().is_some_and(|value| *value == "tun");
        has_tun |=
            directive == "dev-type" && arguments.first().is_some_and(|value| *value == "tun");
    }
    if inline_block.is_some() {
        bail!("OpenVPN profile has an unterminated inline block")
    }
    if !has_client || !has_remote || !has_tun {
        bail!("OpenVPN profile must describe a client tunnel with at least one remote endpoint")
    }
    Ok(())
}

fn connection_uuids() -> Result<BTreeSet<String>> {
    let output = Command::new(NMCLI)
        .args(["--terse", "--get-values", "UUID", "connection", "show"])
        .output()
        .context("cannot list NetworkManager connections")?;
    if !output.status.success() {
        bail!("NetworkManager could not list connections")
    }
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn configure_imported_connection(uuid: &str, name: &str, username: &str) -> Result<()> {
    let permission = format!("user:{username}");
    let status = Command::new(NMCLI)
        .args([
            "connection",
            "modify",
            "uuid",
            uuid,
            "connection.id",
            name,
            "connection.permissions",
            &permission,
            "connection.autoconnect",
            "no",
        ])
        .status()
        .context("cannot constrain the imported OpenVPN connection")?;
    if !status.success() {
        bail!("NetworkManager could not constrain the imported OpenVPN connection")
    }
    Ok(())
}

fn verify_imported_connection(uuid: &str, name: &str, username: &str) -> Result<()> {
    let output = Command::new(NMCLI)
        .args([
            "--get-values",
            "connection.type,connection.id,connection.permissions,connection.autoconnect",
            "connection",
            "show",
            "uuid",
            uuid,
        ])
        .output()
        .context("cannot verify the imported OpenVPN connection")?;
    if !output.status.success() {
        bail!("NetworkManager could not inspect the imported OpenVPN connection")
    }
    let output = String::from_utf8(output.stdout)?;
    let values = output.lines().map(str::trim).collect::<Vec<_>>();
    let expected_permission = format!("user:{username}");
    if values != ["vpn", name, expected_permission.as_str(), "no"] {
        bail!("imported OpenVPN connection verification failed")
    }
    Ok(())
}

fn delete_connection(uuid: &str) -> Result<()> {
    let status = Command::new(NMCLI)
        .args(["connection", "delete", "uuid", uuid])
        .status()
        .context("cannot remove imported NetworkManager connection")?;
    if !status.success() {
        bail!("NetworkManager could not remove the imported connection")
    }
    Ok(())
}

fn restore(snapshot_id: &str, expected_owner_uid: Option<u32>, unattended: bool) -> Result<()> {
    validate_transaction_id(snapshot_id)?;
    let path = transaction_path(Path::new(TRANSACTION_DIRECTORY), snapshot_id)?;
    let mut transaction = load_transaction(&path, true)?;
    if expected_owner_uid.is_some_and(|uid| uid != transaction.owner_uid) {
        bail!("network transaction does not belong to the registered Air owner")
    }
    if transaction.status == TransactionStatus::RolledBack {
        clear_active_transaction(snapshot_id, Path::new(ACTIVE_TRANSACTION_PATH), true)?;
        return Ok(());
    }
    if unattended && transaction.status != TransactionStatus::PendingConfirmation {
        return Ok(());
    }

    if let Err(error) = apply_rollback_plan(&transaction.rollback) {
        transaction.status = TransactionStatus::RollbackFailed;
        transaction.updated_at_unix = unix_time()?;
        write_transaction(&path, &transaction, true)?;
        return Err(
            error.context("protected network rollback did not complete; fail-closed rules remain")
        );
    }

    transaction.status = TransactionStatus::RolledBack;
    transaction.updated_at_unix = unix_time()?;
    write_transaction(&path, &transaction, true)?;
    clear_active_transaction(snapshot_id, Path::new(ACTIVE_TRANSACTION_PATH), true)
}

fn apply_rollback_plan(plan: &RollbackPlan) -> Result<()> {
    validate_rollback_plan(plan)?;
    let mut active = active_connection_uuids()?;
    for uuid in &plan.deactivate_connection_uuids {
        if active.contains(uuid) {
            nmcli_connection_action("down", uuid)
                .with_context(|| format!("cannot deactivate Air connection {uuid}"))?;
            active.remove(uuid);
        }
    }
    for uuid in &plan.reactivate_connection_uuids {
        if !active.contains(uuid) {
            nmcli_connection_action("up", uuid)
                .with_context(|| format!("cannot reactivate previous connection {uuid}"))?;
            active.insert(uuid.clone());
        }
    }

    let observed = active_connection_uuids()?;
    if plan
        .deactivate_connection_uuids
        .iter()
        .any(|uuid| observed.contains(uuid))
        || plan
            .reactivate_connection_uuids
            .iter()
            .any(|uuid| !observed.contains(uuid))
    {
        bail!("NetworkManager connection rollback verification failed")
    }

    if plan.delete_air_nft_table && air_nft_table_exists()? {
        let status = Command::new(NFT)
            .args(["delete", "table", AIR_NFT_FAMILY, AIR_NFT_TABLE])
            .status()
            .context("cannot remove the Air nftables table")?;
        if !status.success() || air_nft_table_exists()? {
            bail!("Air nftables rollback verification failed")
        }
    }
    if plan.stop_v2raya && system_service_active("v2raya.service")? {
        let status = Command::new(SYSTEMCTL)
            .args(["stop", "v2raya.service"])
            .status()
            .context("cannot stop v2rayA during network rollback")?;
        if !status.success() || system_service_active("v2raya.service")? {
            bail!("v2rayA rollback verification failed")
        }
    }
    Ok(())
}

fn active_connection_uuids() -> Result<BTreeSet<String>> {
    let output = Command::new(NMCLI)
        .args([
            "--terse",
            "--get-values",
            "UUID",
            "connection",
            "show",
            "--active",
        ])
        .output()
        .context("cannot list active NetworkManager connections")?;
    if !output.status.success() {
        bail!("NetworkManager could not list active connections")
    }
    let values = String::from_utf8(output.stdout)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if values.iter().any(|uuid| !valid_uuid(uuid)) {
        bail!("NetworkManager returned an invalid connection UUID")
    }
    Ok(values)
}

fn nmcli_connection_action(action: &str, uuid: &str) -> Result<()> {
    if !matches!(action, "up" | "down") || !valid_uuid(uuid) {
        bail!("invalid closed NetworkManager rollback action")
    }
    let status = Command::new(NMCLI)
        .args(["connection", action, "uuid", uuid])
        .status()
        .context("cannot start NetworkManager rollback action")?;
    if !status.success() {
        bail!("NetworkManager rollback action failed")
    }
    Ok(())
}

fn air_nft_table_exists() -> Result<bool> {
    let status = Command::new(NFT)
        .args(["list", "table", AIR_NFT_FAMILY, AIR_NFT_TABLE])
        .status()
        .context("cannot inspect the Air nftables table")?;
    Ok(status.success())
}

fn system_service_active(unit: &str) -> Result<bool> {
    if unit != "v2raya.service" {
        bail!("network rollback requested an unmanaged system service")
    }
    let status = Command::new(SYSTEMCTL)
        .args(["is-active", "--quiet", unit])
        .status()
        .context("cannot inspect v2rayA service state")?;
    Ok(status.success())
}

fn validate_rollback_plan(plan: &RollbackPlan) -> Result<()> {
    if plan.deactivate_connection_uuids.len() > 8
        || plan.reactivate_connection_uuids.len() > 8
        || plan
            .deactivate_connection_uuids
            .iter()
            .chain(&plan.reactivate_connection_uuids)
            .any(|uuid| !valid_uuid(uuid))
    {
        bail!("network transaction contains an invalid bounded rollback plan")
    }
    Ok(())
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn validate_transaction_id(value: &str) -> Result<()> {
    if !(8..=64).contains(&value.len())
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        bail!("invalid Air network transaction id")
    }
    Ok(())
}

fn transaction_path(directory: &Path, id: &str) -> Result<PathBuf> {
    validate_transaction_id(id)?;
    Ok(directory.join(format!("{id}.json")))
}

fn load_transaction(path: &Path, enforce_root_owner: bool) -> Result<NetworkTransaction> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("cannot inspect network transaction {}", path.display()))?;
    validate_private_regular_file(&metadata, enforce_root_owner)?;
    if metadata.len() > MAX_TRANSACTION_BYTES {
        bail!("network transaction journal is oversized")
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
        .with_context(|| format!("cannot open network transaction {}", path.display()))?
        .take(MAX_TRANSACTION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_TRANSACTION_BYTES {
        bail!("network transaction journal is oversized")
    }
    let transaction: NetworkTransaction =
        serde_json::from_slice(&bytes).context("network transaction journal is invalid")?;
    if transaction.schema != 1 {
        bail!("unsupported network transaction schema")
    }
    validate_transaction_id(&transaction.id)?;
    if path.file_stem().and_then(|value| value.to_str()) != Some(transaction.id.as_str()) {
        bail!("network transaction id does not match its journal filename")
    }
    validate_rollback_plan(&transaction.rollback)?;
    Ok(transaction)
}

fn write_transaction(
    path: &Path,
    transaction: &NetworkTransaction,
    enforce_root_owner: bool,
) -> Result<()> {
    let parent = path
        .parent()
        .context("network transaction path has no parent")?;
    ensure_private_directory(parent, enforce_root_owner)?;
    let temporary = tempfile::NamedTempFile::new_in(parent)
        .context("cannot create private network transaction update")?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    serde_json::to_writer_pretty(temporary.as_file(), transaction)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .context("cannot persist network transaction update")?;
    Ok(())
}

fn state_from_paths(
    active_path: &Path,
    directory: &Path,
    enforce_root_owner: bool,
) -> Result<NetworkState> {
    let active = match read_active_transaction(active_path, enforce_root_owner) {
        Ok(active) => active,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok(inactive_state());
        }
        Err(error) => return Err(error),
    };
    let path = transaction_path(directory, &active.transaction_id)?;
    let transaction = load_transaction(&path, enforce_root_owner)?;
    let (mode, status, verified, reason) = transaction_view(&transaction);
    Ok(NetworkState {
        schema: 1,
        backend_ready: backend_ready(),
        mode,
        transaction_id: Some(transaction.id),
        owner_uid: Some(transaction.owner_uid),
        status,
        rollback_deadline_unix: Some(transaction.rollback_deadline_unix),
        verified,
        reason: reason.into(),
    })
}

fn inactive_state() -> NetworkState {
    NetworkState {
        schema: 1,
        backend_ready: backend_ready(),
        mode: "inactive",
        transaction_id: None,
        owner_uid: None,
        status: "inactive",
        rollback_deadline_unix: None,
        verified: true,
        reason: "no Air-managed protected network transaction is active".into(),
    }
}

fn transaction_view(
    transaction: &NetworkTransaction,
) -> (&'static str, &'static str, bool, &'static str) {
    let mode = match transaction.mode {
        NetworkMode::OpenvpnOverV2raya => "openvpn_over_v2raya",
        NetworkMode::V2rayaTransparent => "v2raya_transparent",
    };
    match transaction.status {
        TransactionStatus::PendingConfirmation => (
            mode,
            "pending_confirmation",
            false,
            "network change is waiting for local connectivity confirmation",
        ),
        TransactionStatus::Confirmed => (
            mode,
            "confirmed",
            true,
            "protected network transaction was independently confirmed",
        ),
        TransactionStatus::RolledBack => (
            "inactive",
            "rolled_back",
            true,
            "the previous network state was restored",
        ),
        TransactionStatus::RollbackFailed => (
            mode,
            "rollback_failed",
            false,
            "automatic rollback failed and fail-closed rules remain active",
        ),
    }
}

fn read_active_transaction(path: &Path, enforce_root_owner: bool) -> Result<ActiveTransaction> {
    let metadata = fs::symlink_metadata(path)?;
    validate_private_regular_file(&metadata, enforce_root_owner)?;
    if metadata.len() > MAX_TRANSACTION_BYTES {
        bail!("active network transaction marker is oversized")
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)?;
    let active: ActiveTransaction = serde_json::from_reader(file)?;
    if active.schema != 1 {
        bail!("unsupported active network transaction schema")
    }
    validate_transaction_id(&active.transaction_id)?;
    Ok(active)
}

fn clear_active_transaction(id: &str, path: &Path, enforce_root_owner: bool) -> Result<()> {
    let active = match read_active_transaction(path, enforce_root_owner) {
        Ok(active) => active,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if active.transaction_id != id {
        bail!("refusing to clear a different active network transaction")
    }
    fs::remove_file(path).context("cannot clear the active network transaction marker")
}

fn validate_private_regular_file(metadata: &fs::Metadata, enforce_root_owner: bool) -> Result<()> {
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 {
        bail!("network transaction state must be a private regular file")
    }
    if enforce_root_owner && metadata.uid() != 0 {
        bail!("network transaction state must be owned by root")
    }
    Ok(())
}

fn ensure_private_directory(path: &Path, enforce_root_owner: bool) -> Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || metadata.mode() & 0o077 != 0 {
        bail!("network transaction directory is not private")
    }
    if enforce_root_owner && metadata.uid() != 0 {
        bail!("network transaction directory must be owned by root")
    }
    Ok(())
}

fn unix_time() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

struct TemporaryProfile {
    path: PathBuf,
}

impl TemporaryProfile {
    fn create(contents: &[u8]) -> Result<Self> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = Path::new(RUNTIME_DIRECTORY).join(format!(
            "openvpn-import-{}-{timestamp}.ovpn",
            std::process::id()
        ));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .context("cannot create the private OpenVPN import file")?;
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TemporaryProfile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE_PROFILE: &[u8] = br#"
client
dev tun
proto udp
remote vpn.example.test 1194
auth-user-pass
<ca>
-----BEGIN CERTIFICATE-----
test
-----END CERTIFICATE-----
</ca>
"#;

    #[test]
    fn accepts_a_bounded_client_profile_with_inline_material() {
        validate_openvpn_profile(SAFE_PROFILE).unwrap();
        validate_profile_name("Air Engineering VPN").unwrap();
    }

    #[test]
    fn rejects_scripts_plugins_and_external_secret_files() {
        for directive in ["up /tmp/run", "plugin evil.so", "key /etc/shadow"] {
            let profile = format!("client\ndev tun\nremote vpn.example.test 1194\n{directive}\n");
            assert!(validate_openvpn_profile(profile.as_bytes()).is_err());
        }
    }

    #[test]
    fn rejects_tap_profiles_and_unterminated_inline_blocks() {
        assert!(
            validate_openvpn_profile(b"client\ndev tap\nremote vpn.example.test 1194\n").is_err()
        );
        assert!(
            validate_openvpn_profile(b"client\ndev tun\nremote vpn.example.test\n<ca>\nvalue")
                .is_err()
        );
    }

    #[test]
    fn profile_names_cannot_inject_nmcli_arguments() {
        assert!(validate_profile_name("engineering-vpn").is_ok());
        assert!(validate_profile_name("--ask\nconnection delete all").is_err());
    }

    #[test]
    fn rollback_plan_accepts_only_bounded_networkmanager_uuids() {
        let safe = RollbackPlan {
            deactivate_connection_uuids: vec!["12345678-1234-1234-1234-123456789abc".into()],
            reactivate_connection_uuids: vec!["abcdef01-2345-6789-abcd-ef0123456789".into()],
            delete_air_nft_table: true,
            stop_v2raya: true,
        };
        assert!(validate_rollback_plan(&safe).is_ok());
        let mut unsafe_plan = safe;
        unsafe_plan.deactivate_connection_uuids = vec!["all; connection delete".into()];
        assert!(validate_rollback_plan(&unsafe_plan).is_err());
    }

    #[test]
    fn transaction_ids_cannot_escape_the_root_owned_journal() {
        assert!(validate_transaction_id("network-12345678").is_ok());
        assert!(validate_transaction_id("../../etc/shadow").is_err());
        assert!(transaction_path(Path::new("/state"), "network-12345678").is_ok());
    }

    #[test]
    fn read_only_state_reports_a_private_pending_transaction() {
        let temporary = tempfile::tempdir().unwrap();
        let transactions = temporary.path().join("transactions");
        ensure_private_directory(&transactions, false).unwrap();
        let transaction = NetworkTransaction {
            schema: 1,
            id: "network-12345678".into(),
            owner_uid: 1000,
            mode: NetworkMode::OpenvpnOverV2raya,
            status: TransactionStatus::PendingConfirmation,
            created_at_unix: 1,
            updated_at_unix: 1,
            rollback_deadline_unix: 121,
            rollback: RollbackPlan {
                deactivate_connection_uuids: vec![],
                reactivate_connection_uuids: vec![],
                delete_air_nft_table: true,
                stop_v2raya: false,
            },
        };
        let transaction_path = transaction_path(&transactions, &transaction.id).unwrap();
        write_transaction(&transaction_path, &transaction, false).unwrap();
        let active_path = temporary.path().join("active.json");
        fs::write(
            &active_path,
            serde_json::to_vec(&ActiveTransaction {
                schema: 1,
                transaction_id: transaction.id.clone(),
            })
            .unwrap(),
        )
        .unwrap();
        fs::set_permissions(&active_path, fs::Permissions::from_mode(0o600)).unwrap();

        let state = state_from_paths(&active_path, &transactions, false).unwrap();
        assert_eq!(state.mode, "openvpn_over_v2raya");
        assert_eq!(state.status, "pending_confirmation");
        assert_eq!(state.owner_uid, Some(1000));
        assert!(!state.verified);
    }
}
