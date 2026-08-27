use anyhow::{Context, Result, bail};
use clap::Parser;
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    time::Duration,
};
use tracing::{info, warn};

const DEVICE_DIRECTORY: &str = "/var/lib/infinimesh-air/device";
const PRIVATE_KEY_FILE: &str = "identity.key";
const PUBLIC_KEY_FILE: &str = "identity.pub";
const OWNER_FILE: &str = "identity.json";
const SOCKET_PATH: &str = "/run/infinimesh-air/deviced.sock";
const MAX_REQUEST_BYTES: usize = 8 * 1024;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
enum LocalRequest {
    Status,
    PairingStatus,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerRegistration {
    schema: u32,
    owner_uid: u32,
    public_key_sha256: String,
    registered_at: u64,
}

#[derive(Debug, Serialize)]
struct DeviceStatus<'a> {
    schema: u32,
    component: &'a str,
    version: &'a str,
    owner_uid: u32,
    public_key_sha256: &'a str,
    registered_at: u64,
    pairing_configured: bool,
    relay_connected: bool,
    workspace_access: bool,
    relay_payload_access: &'a str,
}

#[derive(Debug, Serialize)]
struct LocalResponse<T: Serialize> {
    schema: u32,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Parser)]
#[command(name = "air-deviced", version)]
struct Args {
    #[arg(long)]
    check: bool,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let args = Args::parse();
    let uid = current_uid();
    if uid == 0 {
        bail!("air-deviced must run as the dedicated non-root infinimesh-air user")
    }

    if args.check {
        let socket_ready = UnixStream::connect(SOCKET_PATH).is_ok();
        println!(
            "{}",
            serde_json::json!({
                "component": "air-deviced",
                "version": env!("CARGO_PKG_VERSION"),
                "uid": uid,
                "identity_present": Path::new(DEVICE_DIRECTORY).join(PRIVATE_KEY_FILE).exists(),
                "socket": SOCKET_PATH,
                "socket_ready": socket_ready,
                "owner_registered": load_owner_at(&Path::new(DEVICE_DIRECTORY).join(OWNER_FILE)).is_ok(),
                "workspace_access": false,
                "relay_payload_access": "ciphertext_only"
            })
        );
        return Ok(());
    }

    let public_key = ensure_identity_at(Path::new(DEVICE_DIRECTORY))?;
    let listener = bind_listener(Path::new(SOCKET_PATH))?;
    info!("air-deviced started for dedicated uid {}", uid);
    info!(public_key = %hex_encode(&public_key), "device identity is ready");
    info!(socket = SOCKET_PATH, "local device socket is ready");
    for connection in listener.incoming() {
        match connection {
            Ok(stream) => {
                if let Err(error) =
                    handle_connection(stream, &Path::new(DEVICE_DIRECTORY).join(OWNER_FILE))
                {
                    warn!(error = %error, "local device request was rejected");
                }
            }
            Err(error) => warn!(error = %error, "cannot accept local device connection"),
        }
    }
    Ok(())
}

fn bind_listener(path: &Path) -> Result<UnixListener> {
    let parent = path
        .parent()
        .context("device socket has no parent directory")?;
    if !parent.is_dir() {
        bail!(
            "device runtime directory is unavailable: {}; systemd must create it",
            parent.display()
        )
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(path)
            .with_context(|| format!("cannot remove stale device socket {}", path.display()))?,
        Ok(_) => bail!(
            "refusing to replace a non-socket path at {}",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
        }
    }
    let listener = UnixListener::bind(path)
        .with_context(|| format!("cannot bind device socket {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}

fn handle_connection(mut stream: UnixStream, owner_path: &Path) -> Result<()> {
    stream.set_read_timeout(Some(CONNECTION_TIMEOUT))?;
    stream.set_write_timeout(Some(CONNECTION_TIMEOUT))?;

    let peer_uid = peer_uid(&stream).context("cannot authenticate local socket peer")?;

    // Drain one bounded frame before an authorization error so Linux does not
    // replace the structured response with a reset caused by unread socket data.
    let mut bytes = Vec::new();
    BufReader::new(&stream)
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_until(b'\n', &mut bytes)?;

    let owner = match load_owner_at(owner_path) {
        Ok(owner) => owner,
        Err(error) => {
            write_error(&mut stream, "device_owner_unavailable")?;
            return Err(error);
        }
    };
    if peer_uid != owner.owner_uid {
        write_error(&mut stream, "caller_is_not_registered_owner")?;
        bail!(
            "socket peer UID {} does not match registered owner UID {}",
            peer_uid,
            owner.owner_uid
        )
    }

    if bytes.len() > MAX_REQUEST_BYTES {
        write_error(&mut stream, "request_too_large")?;
        bail!("local request exceeds {MAX_REQUEST_BYTES} bytes")
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    let request: LocalRequest = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            write_error(&mut stream, "invalid_request")?;
            return Err(error).context("local request is not valid protocol JSON");
        }
    };

    match request {
        LocalRequest::Status | LocalRequest::PairingStatus => {
            let status = DeviceStatus {
                schema: 1,
                component: "air-deviced",
                version: env!("CARGO_PKG_VERSION"),
                owner_uid: owner.owner_uid,
                public_key_sha256: &owner.public_key_sha256,
                registered_at: owner.registered_at,
                pairing_configured: false,
                relay_connected: false,
                workspace_access: false,
                relay_payload_access: "ciphertext_only",
            };
            write_response(
                &mut stream,
                &LocalResponse {
                    schema: 1,
                    ok: true,
                    result: Some(status),
                    error: None,
                },
            )
        }
    }
}

fn load_owner_at(path: &Path) -> Result<OwnerRegistration> {
    let owner: OwnerRegistration = serde_json::from_slice(
        &fs::read(path)
            .with_context(|| format!("cannot read owner state at {}", path.display()))?,
    )
    .with_context(|| format!("invalid owner state at {}", path.display()))?;
    if owner.schema != 1
        || owner.owner_uid == 0
        || owner.public_key_sha256.len() != 64
        || !owner
            .public_key_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("owner state is unsupported or invalid")
    }
    Ok(owner)
}

fn write_error(stream: &mut UnixStream, error: &str) -> Result<()> {
    write_response(
        stream,
        &LocalResponse::<serde_json::Value> {
            schema: 1,
            ok: false,
            result: None,
            error: Some(error.into()),
        },
    )
}

fn write_response<T: Serialize>(stream: &mut UnixStream, response: &T) -> Result<()> {
    serde_json::to_writer(&mut *stream, response)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> Result<u32> {
    use nix::sys::socket::{getsockopt, sockopt::PeerCredentials};
    Ok(getsockopt(stream, PeerCredentials)?.uid())
}

#[cfg(not(target_os = "linux"))]
fn peer_uid(stream: &UnixStream) -> Result<u32> {
    let (uid, _) = nix::unistd::getpeereid(stream)?;
    Ok(uid.as_raw())
}

fn ensure_identity_at(directory: &Path) -> Result<[u8; 32]> {
    fs::create_dir_all(directory)
        .with_context(|| format!("cannot create device directory {}", directory.display()))?;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;

    let private_path = directory.join(PRIVATE_KEY_FILE);
    let public_path = directory.join(PUBLIC_KEY_FILE);
    let signing_key = if private_path.exists() {
        let bytes = fs::read(&private_path)
            .with_context(|| format!("cannot read device identity {}", private_path.display()))?;
        let secret: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("device private key must contain exactly 32 bytes"))?;
        SigningKey::from_bytes(&secret)
    } else {
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret).context("cannot obtain operating-system randomness")?;
        write_new_file(&private_path, &secret, 0o600)?;
        SigningKey::from_bytes(&secret)
    };

    let public = signing_key.verifying_key().to_bytes();
    if public_path.exists() {
        let observed = fs::read(&public_path)
            .with_context(|| format!("cannot read device public key {}", public_path.display()))?;
        if observed.as_slice() != public {
            bail!("device public key does not match the private identity")
        }
    } else {
        write_new_file(&public_path, &public, 0o644)?;
    }
    Ok(public)
}

fn write_new_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(path);
        return Err(error).with_context(|| format!("cannot persist {}", path.display()));
    }
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn current_uid() -> u32 {
    nix::unistd::getuid().as_raw()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn write_owner(path: &Path, owner_uid: u32) {
        fs::write(
            path,
            serde_json::to_vec(&serde_json::json!({
                "schema": 1,
                "owner_uid": owner_uid,
                "public_key_sha256": "a".repeat(64),
                "registered_at": 1234
            }))
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn creates_a_stable_private_device_identity() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("device");

        let first = ensure_identity_at(&directory).unwrap();
        let private_before = fs::read(directory.join(PRIVATE_KEY_FILE)).unwrap();
        let second = ensure_identity_at(&directory).unwrap();

        assert_eq!(first, second);
        assert_eq!(
            private_before,
            fs::read(directory.join(PRIVATE_KEY_FILE)).unwrap()
        );
        assert_eq!(private_before.len(), 32);
        assert_eq!(
            fs::metadata(directory.join(PRIVATE_KEY_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn refuses_to_replace_a_corrupt_identity() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("device");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(PRIVATE_KEY_FILE), b"corrupt").unwrap();

        assert!(ensure_identity_at(&directory).is_err());
        assert_eq!(
            fs::read(directory.join(PRIVATE_KEY_FILE)).unwrap(),
            b"corrupt"
        );
    }

    #[test]
    fn status_protocol_accepts_only_the_registered_peer_uid() {
        let root = tempfile::tempdir().unwrap();
        let owner_path = root.path().join(OWNER_FILE);
        write_owner(&owner_path, current_uid());
        let (server, mut client) = UnixStream::pair().unwrap();
        let server_owner_path = owner_path.clone();
        let worker = std::thread::spawn(move || handle_connection(server, &server_owner_path));

        client.write_all(b"{\"method\":\"status\"}\n").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        worker.join().unwrap().unwrap();

        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"]["owner_uid"], current_uid());
        assert_eq!(response["result"]["workspace_access"], false);
        assert!(response.get("private_key").is_none());
    }

    #[test]
    fn status_protocol_rejects_a_different_peer_uid() {
        let root = tempfile::tempdir().unwrap();
        let owner_path = root.path().join(OWNER_FILE);
        write_owner(&owner_path, current_uid().saturating_add(1));
        let (server, mut client) = UnixStream::pair().unwrap();
        let server_owner_path = owner_path.clone();
        let worker = std::thread::spawn(move || handle_connection(server, &server_owner_path));

        client.write_all(b"{\"method\":\"status\"}\n").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(worker.join().unwrap().is_err());

        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(response["error"], "caller_is_not_registered_owner");
    }

    #[test]
    fn socket_binding_never_replaces_a_non_socket_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("deviced.sock");
        fs::write(&path, b"keep").unwrap();

        assert!(bind_listener(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
}
