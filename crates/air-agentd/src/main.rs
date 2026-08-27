mod rime;

use air_core::{
    AIR_SYSTEM_BUS_NAME, AIR_SYSTEM_INTERFACE, AIR_SYSTEM_OBJECT_PATH, ComponentState, HostFacts,
    SystemHealth,
};
use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tracing::{info, warn};

const UBUNTU_PACKAGE_PLAN_VERSION: u64 = 2026082501;
const INSTALL_RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);
const INSTALL_METHOD_TIMEOUT: Duration = Duration::from_secs(35 * 60);
const GNOME_SHELL_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
const GNOME_SHELL_POLL_INTERVAL: Duration = Duration::from_millis(250);
const POLKIT_AGENT_SETTLE_INTERVAL: Duration = Duration::from_secs(2);
const MANAGED_COMPONENTS: [&str; 10] = [
    "chatgpt_desktop",
    "codex_cli",
    "claude_desktop",
    "claude_code",
    "cc_switch",
    "happy_infinimesh",
    "v2raya",
    "v2ray_core",
    "rime_ice",
    "rustdesk",
];

#[derive(Debug, Serialize)]
struct AutomaticInstallStatus<'a> {
    schema: u32,
    updated_at: u64,
    status: &'a str,
    phase: &'a str,
    detail: String,
}

#[derive(Debug, Deserialize)]
struct OwnerRegistration {
    owner_uid: u32,
}

#[derive(Debug, Parser)]
#[command(name = "air-agentd", version)]
struct Args {
    #[arg(long)]
    check: bool,
    #[arg(long)]
    repair_rime: bool,
    #[arg(long, requires = "repair_rime")]
    replace_existing_rime: bool,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let args = Args::parse();
    let uid = current_uid();
    if uid == Some(0) {
        bail!("air-agentd must run as the registered desktop user, never root")
    }

    if args.check {
        let package_state = query_component_state("ubuntu_packages").ok();
        let automatic_install = load_automatic_status().ok().flatten();
        println!(
            "{}",
            serde_json::json!({
                "component": "air-agentd",
                "version": env!("CARGO_PKG_VERSION"),
                "uid": uid,
                "session_type": env::var("XDG_SESSION_TYPE").ok(),
                "runtime_directory": env::var("XDG_RUNTIME_DIR").ok(),
                "happy_connected": false,
                "ubuntu_packages_installed": package_state.as_ref().map(|state| state.installed),
                "ubuntu_package_plan_version": package_state.as_ref().and_then(|state| state.manifest_version),
                "automatic_install": automatic_install,
                "cloud_payload_access": "opaque_session_frames_only"
            })
        );
        return Ok(());
    }

    if args.repair_rime {
        let policy = if args.replace_existing_rime {
            rime::ExistingConfigPolicy::Replace
        } else {
            rime::ExistingConfigPolicy::Preserve
        };
        let outcome = rime::deploy(policy)?;
        println!("{}", serde_json::to_string_pretty(&outcome)?);
        return Ok(());
    }

    info!("air-agentd started for uid {:?}", uid);
    loop {
        let _ = write_automatic_status("applying", "preflight", "checking the supported host");
        if let Err(error) = ensure_complete_stack() {
            let _ = write_automatic_status("paused", "configuration", &error.to_string());
            warn!(error = %error, "automatic Air configuration is paused");
        }
        thread::sleep(INSTALL_RETRY_INTERVAL);
    }
}

fn ensure_complete_stack() -> Result<()> {
    ensure_owner_registration()?;
    ensure_ubuntu_packages()?;
    let health = query_system_health()?;
    let manifest_epoch = health.active_manifest_epoch.context(
        "a signed compatibility manifest is not installed; third-party setup remains paused",
    )?;
    if !health.component_backend_ready {
        bail!("the signed third-party component backend is not ready")
    }

    let component_states = MANAGED_COMPONENTS
        .iter()
        .map(|component| Ok((*component, query_component_state(component)?)))
        .collect::<Result<Vec<_>>>()?;
    let pending = installation_plan(&component_states)?;
    if !pending.is_empty() {
        wait_for_gnome_authorization_agent()?;
    }
    for component in pending {
        write_automatic_status(
            "applying",
            component,
            &format!("installing {component} from the verified compatibility manifest"),
        )?;
        install_component(component, manifest_epoch)?;
        if !query_component_state(component)?.installed {
            bail!("{component} installation returned success but independent verification failed")
        }
    }

    if query_component_state("codex_cli")?.installed
        || query_component_state("claude_code")?.installed
    {
        write_automatic_status(
            "applying",
            "provider_configuration",
            "applying saved Codex and Claude Code settings with local credentials",
        )?;
        if let Err(error) = apply_pending_provider_configuration() {
            warn!(error = %error, "saved Provider configuration could not be fully applied");
        }
    }

    write_automatic_status(
        "applying",
        "services",
        "enforcing safe defaults for network and remote-support services",
    )?;
    set_system_service("v2raya", false, false)?;
    set_system_service("rustdesk", false, false)?;
    if component_is_available(&component_states, "happy_infinimesh") {
        ensure_user_service("happy-infinimesh.service")?;
    }

    if component_is_available(&component_states, "rime_ice") {
        write_automatic_status(
            "applying",
            "input_method",
            "deploying the local Rime Ice base",
        )?;
        let rime = rime::deploy(rime::ExistingConfigPolicy::Preserve)?;
        if !rime.preserved_local_files.is_empty() {
            info!(
                preserved_files = rime.preserved_local_files.len(),
                "Rime deployment preserved existing local base files"
            );
        }
    }
    write_automatic_status(
        "awaiting_input",
        "local_configuration",
        "software is installed; Provider, network, pairing and remote-support consent require local input",
    )?;
    Ok(())
}

fn installation_plan<'a>(states: &'a [(&'a str, ComponentState)]) -> Result<Vec<&'a str>> {
    if let Some((component, _)) = states
        .iter()
        .find(|(_, state)| state.required_but_unavailable())
    {
        bail!("required component {component} is unavailable in the active manifest")
    }
    Ok(states
        .iter()
        .filter_map(|(component, state)| state.needs_install().then_some(*component))
        .collect())
}

fn component_is_available(states: &[(&str, ComponentState)], component_id: &str) -> bool {
    states
        .iter()
        .any(|(component, state)| *component == component_id && state.available)
}

fn ensure_owner_registration() -> Result<()> {
    let uid = current_uid().context("cannot determine the desktop user UID")?;
    let connection = zbus::blocking::Connection::system()
        .context("cannot connect to the system D-Bus for owner registration")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call("GetOwner", &())
        .context("cannot query the registered Air owner")?;
    let owner: Option<OwnerRegistration> =
        serde_json::from_str(&json).context("air-sysd returned invalid owner state")?;
    if owner.as_ref().is_some_and(|owner| owner.owner_uid == uid) {
        return Ok(());
    }
    if let Some(owner) = owner {
        bail!(
            "this Air device is already registered to local UID {}; current UID is {}",
            owner.owner_uid,
            uid
        )
    }

    write_automatic_status(
        "applying",
        "device_identity",
        "registering this local desktop user as the Air device owner",
    )?;
    wait_for_gnome_authorization_agent()?;
    let _: () = proxy
        .call("RegisterOwner", &(uid,))
        .context("the local Air owner registration was not authorized")?;

    let json: String = proxy.call("GetOwner", &())?;
    let registered: Option<OwnerRegistration> = serde_json::from_str(&json)?;
    if registered.as_ref().map(|owner| owner.owner_uid) != Some(uid) {
        bail!("air-sysd did not persist the expected local owner UID")
    }
    info!(owner_uid = uid, "local Air owner registration verified");
    Ok(())
}

fn ensure_ubuntu_packages() -> Result<()> {
    let report = HostFacts::probe().evaluate();
    if !report.can_install() {
        let blockers = report
            .blockers()
            .map(|finding| format!("{:?}", finding.code))
            .collect::<Vec<_>>()
            .join(", ");
        bail!("host preflight is blocked: {blockers}")
    }

    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(INSTALL_METHOD_TIMEOUT)
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let state = query_component_state_with_proxy(&proxy, "ubuntu_packages")?;
    if state.installed {
        info!("Ubuntu package plan is already verified");
        return Ok(());
    }

    wait_for_gnome_authorization_agent()?;

    info!(
        manifest_version = UBUNTU_PACKAGE_PLAN_VERSION,
        "requesting automatic Ubuntu package configuration"
    );
    let _: () = proxy
        .call(
            "InstallComponent",
            &("ubuntu_packages", UBUNTU_PACKAGE_PLAN_VERSION),
        )
        .context("Ubuntu package configuration was not authorized or did not complete")?;

    let state = query_component_state("ubuntu_packages")?;
    if !state.installed {
        bail!("air-sysd returned success but Ubuntu package verification is incomplete")
    }
    info!("automatic Ubuntu package configuration verified");
    Ok(())
}

fn wait_for_gnome_authorization_agent() -> Result<()> {
    let connection =
        zbus::blocking::Connection::session().context("cannot connect to the desktop D-Bus")?;
    let proxy = zbus::blocking::fdo::DBusProxy::new(&connection)
        .context("cannot inspect the desktop D-Bus")?;
    let deadline = Instant::now() + GNOME_SHELL_WAIT_TIMEOUT;

    loop {
        let name = zbus::names::BusName::try_from("org.gnome.Shell")?;
        if proxy
            .name_has_owner(name)
            .context("cannot inspect the GNOME Shell D-Bus owner")?
        {
            // GNOME registers its polkit component during shell initialization.
            thread::sleep(POLKIT_AGENT_SETTLE_INTERVAL);
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("GNOME Shell did not become ready for graphical authorization")
        }
        thread::sleep(GNOME_SHELL_POLL_INTERVAL);
    }
}

fn query_component_state(component_id: &str) -> Result<ComponentState> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    query_component_state_with_proxy(&proxy, component_id)
}

fn query_component_state_with_proxy(
    proxy: &zbus::blocking::Proxy<'_>,
    component_id: &str,
) -> Result<ComponentState> {
    let json: String = proxy.call("GetComponentState", &(component_id,))?;
    serde_json::from_str(&json).context("air-sysd returned invalid component state")
}

fn query_system_health() -> Result<SystemHealth> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy.call("GetSystemHealth", &())?;
    serde_json::from_str(&json).context("air-sysd returned invalid system health")
}

fn install_component(component_id: &str, manifest_epoch: u64) -> Result<()> {
    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(INSTALL_METHOD_TIMEOUT)
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let _: () = proxy
        .call("InstallComponent", &(component_id, manifest_epoch))
        .with_context(|| format!("{component_id} was not authorized or could not be installed"))?;
    Ok(())
}

fn apply_pending_provider_configuration() -> Result<()> {
    let current = env::current_exe().context("cannot locate air-agentd")?;
    let sibling = current
        .parent()
        .context("air-agentd executable has no parent directory")?
        .join("airctl");
    let airctl = if sibling.is_file() {
        sibling
    } else {
        "/usr/bin/airctl".into()
    };
    let status = Command::new(airctl)
        .args(["provider", "apply-pending"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("cannot start airctl for pending Provider configuration")?;
    if !status.success() {
        bail!("airctl could not apply every saved Provider configuration")
    }
    Ok(())
}

fn set_system_service(service_id: &str, enabled: bool, running: bool) -> Result<()> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let _: () = proxy.call("SetServiceState", &(service_id, enabled, running))?;
    Ok(())
}

fn ensure_user_service(unit: &str) -> Result<()> {
    let unit_path = Path::new("/usr/lib/systemd/user").join(unit);
    if !unit_path.is_file() {
        bail!("managed user service is not installed: {unit}")
    }
    let status = Command::new("/usr/bin/systemctl")
        .args(["--user", "enable", "--now", unit])
        .status()
        .with_context(|| format!("cannot start user service {unit}"))?;
    if !status.success() {
        bail!("systemctl could not start user service {unit}: {status}")
    }
    Ok(())
}

fn write_automatic_status(status: &str, phase: &str, detail: &str) -> Result<()> {
    let path = automatic_status_path()?;
    let parent = path
        .parent()
        .context("automatic status path has no parent")?;
    fs::create_dir_all(parent)?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    let status = AutomaticInstallStatus {
        schema: 1,
        updated_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        status,
        phase,
        detail: detail.chars().take(500).collect(),
    };
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec_pretty(&status)?)?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn load_automatic_status() -> Result<Option<serde_json::Value>> {
    let path = automatic_status_path()?;
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn automatic_status_path() -> Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("HOME and XDG_DATA_HOME are unavailable")?;
    Ok(base.join("infinimesh-air/automatic-install.json"))
}

fn current_uid() -> Option<u32> {
    let output = Command::new("id").arg("-u").output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().parse().ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::{component_is_available, installation_plan};
    use air_core::ComponentState;
    use std::collections::BTreeMap;

    fn state(
        component_id: &str,
        available: bool,
        required: bool,
        installed: bool,
    ) -> ComponentState {
        ComponentState {
            schema: 1,
            component_id: component_id.into(),
            available,
            required,
            installed,
            managed_by_air: installed,
            manifest_version: Some(1),
            versions: BTreeMap::new(),
        }
    }

    #[test]
    fn optional_unavailable_components_do_not_enter_the_install_plan() {
        let states = [
            (
                "chatgpt_desktop",
                state("chatgpt_desktop", false, false, false),
            ),
            ("codex_cli", state("codex_cli", true, true, false)),
            ("claude_code", state("claude_code", true, true, true)),
        ];
        assert_eq!(installation_plan(&states).unwrap(), ["codex_cli"]);
        assert!(!component_is_available(&states, "chatgpt_desktop"));
        assert!(component_is_available(&states, "codex_cli"));
    }

    #[test]
    fn required_unavailable_components_stop_automatic_installation() {
        let states = [("codex_cli", state("codex_cli", false, true, false))];
        let error = installation_plan(&states).unwrap_err().to_string();
        assert!(error.contains("required component codex_cli is unavailable"));
    }
}
