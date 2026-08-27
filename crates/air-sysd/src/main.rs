mod components;
mod network;
mod owner;
mod packages;
mod services;

use air_core::{
    AIR_SYSTEM_BUS_NAME, AIR_SYSTEM_INTERFACE, AIR_SYSTEM_OBJECT_PATH, AuthorizationContext,
    ComponentId, PrivilegedRequest, ServiceId, SystemHealth, authorize_privileged,
};
use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    str::FromStr,
    sync::{Mutex, MutexGuard},
    thread,
};
use zbus::{blocking::Connection, fdo, message::Header};

#[derive(Debug, Parser)]
#[command(name = "air-sysd", version)]
struct Args {
    #[arg(long)]
    check: bool,
    #[arg(long, value_name = "JSON")]
    validate_request: Option<PathBuf>,
    #[arg(long)]
    subject_uid: Option<u32>,
    #[arg(long)]
    owner_uid: Option<u32>,
    #[arg(long)]
    active_session: bool,
    #[arg(long)]
    local_session: bool,
    #[arg(long)]
    polkit_authorized: bool,
    #[arg(long, value_enum, hide = true)]
    package_worker: Option<PackageWorkerAction>,
    #[arg(long, value_enum, hide = true)]
    component_worker: Option<ComponentWorkerAction>,
    #[arg(long, hide = true)]
    component_id: Option<String>,
    #[arg(long, hide = true)]
    preserve_user_data: bool,
    #[arg(long, hide = true)]
    self_remove_worker: bool,
    #[arg(long, hide = true)]
    purge_system_data: bool,
    #[arg(long, hide = true)]
    manifest_version: Option<u64>,
    #[arg(long, value_name = "TRANSACTION_ID", hide = true)]
    network_rollback: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PackageWorkerAction {
    Install,
    Rollback,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ComponentWorkerAction {
    Install,
    Remove,
}

struct AirSystem {
    owner_lock: Mutex<()>,
    network_lock: Mutex<()>,
    package_lock: Mutex<()>,
    service_lock: Mutex<()>,
}

#[zbus::interface(name = "com.infinimesh.Air.System1")]
impl AirSystem {
    fn register_owner(
        &self,
        owner_uid: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let _guard = self.lock_owner_transaction()?;
        let caller_uid = caller_uid(&header)?;
        validate_owner_registration(caller_uid, owner_uid)?;
        authorize_polkit(&header, "com.infinimesh.air.manage-system")?;
        owner::register(owner_uid).map_err(operation_failed)?;
        Ok(())
    }

    fn get_owner(&self) -> fdo::Result<String> {
        serde_json::to_string(&owner::state().map_err(operation_failed)?)
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn install_component(
        &self,
        component_id: &str,
        manifest_version: u64,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        match ComponentId::from_str(component_id) {
            Ok(ComponentId::UbuntuPackages) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                run_package_worker(PackageWorkerAction::Install, Some(manifest_version))
                    .map_err(operation_failed)
            }
            Ok(ComponentId::AirPackages) => Ok(()),
            Ok(ComponentId::Openvpn) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                run_package_worker(PackageWorkerAction::Install, Some(manifest_version))
                    .map_err(operation_failed)
            }
            Ok(component_id) if components::is_managed(component_id) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                run_component_worker(
                    ComponentWorkerAction::Install,
                    component_id,
                    Some(manifest_version),
                    true,
                )
                .map_err(operation_failed)
            }
            Ok(_) => mutation_unavailable(),
            Err(error) => Err(fdo::Error::InvalidArgs(error.to_string())),
        }
    }

    fn remove_component(
        &self,
        component_id: &str,
        preserve_user_data: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        match ComponentId::from_str(component_id) {
            Ok(ComponentId::UbuntuPackages) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                run_package_worker(PackageWorkerAction::Rollback, None).map_err(operation_failed)
            }
            Ok(ComponentId::AirPackages) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                schedule_self_remove(!preserve_user_data).map_err(operation_failed)
            }
            Ok(component_id) if components::is_managed(component_id) => {
                let _guard = self.lock_package_transaction()?;
                authorize_system_mutation(&header)?;
                run_component_worker(
                    ComponentWorkerAction::Remove,
                    component_id,
                    None,
                    preserve_user_data,
                )
                .map_err(operation_failed)
            }
            Ok(_) => mutation_unavailable(),
            Err(error) => Err(fdo::Error::InvalidArgs(error.to_string())),
        }
    }

    fn set_service_state(
        &self,
        service_id: &str,
        enabled: bool,
        running: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        match ServiceId::from_str(service_id) {
            Ok(service_id @ (ServiceId::AirDeviced | ServiceId::V2raya | ServiceId::Rustdesk)) => {
                let _guard = self.lock_service_transaction()?;
                authorize_system_mutation(&header)?;
                services::set_state(service_id, enabled, running).map_err(operation_failed)
            }
            Ok(_) => mutation_unavailable(),
            Err(error) => Err(fdo::Error::InvalidArgs(error.to_string())),
        }
    }

    fn import_open_vpn(
        &self,
        profile_contents: Vec<u8>,
        profile_name: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        let _guard = self.lock_network_transaction()?;
        let owner_uid = authorize_network_mutation(&header)?;
        let profile = network::import_openvpn(&profile_contents, profile_name, owner_uid)
            .map_err(operation_failed)?;
        serde_json::to_string(&profile).map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn activate_network_chain(
        &self,
        _openvpn_profile_id: &str,
        _v2raya_node_id: &str,
        _policy_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let _guard = self.lock_network_transaction()?;
        authorize_network_mutation(&header)?;
        mutation_unavailable()
    }

    fn activate_transparent_proxy(
        &self,
        _v2raya_node_id: &str,
        _policy_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let _guard = self.lock_network_transaction()?;
        authorize_network_mutation(&header)?;
        mutation_unavailable()
    }

    fn deactivate_network_mode(
        &self,
        transaction_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        let _guard = self.lock_network_transaction()?;
        let owner_uid = authorize_network_mutation(&header)?;
        let state =
            network::restore_snapshot(transaction_id, owner_uid).map_err(operation_failed)?;
        serde_json::to_string(&state).map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn restore_network_snapshot(
        &self,
        snapshot_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        let _guard = self.lock_network_transaction()?;
        let owner_uid = authorize_network_mutation(&header)?;
        let state = network::restore_snapshot(snapshot_id, owner_uid).map_err(operation_failed)?;
        serde_json::to_string(&state).map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn get_network_state(&self) -> fdo::Result<String> {
        serde_json::to_string(&network::state().map_err(operation_failed)?)
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn get_system_health(&self) -> fdo::Result<String> {
        serde_json::to_string(&health()).map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn get_component_state(&self, component_id: &str) -> fdo::Result<String> {
        match ComponentId::from_str(component_id) {
            Ok(ComponentId::UbuntuPackages) => {
                serde_json::to_string(&packages::state().map_err(operation_failed)?)
                    .map_err(|error| fdo::Error::Failed(error.to_string()))
            }
            Ok(component_id) if components::is_managed(component_id) => {
                serde_json::to_string(&components::state(component_id).map_err(operation_failed)?)
                    .map_err(|error| fdo::Error::Failed(error.to_string()))
            }
            Ok(ComponentId::AirPackages) => serde_json::to_string(
                &package_component_state("air_packages", "infinimesh-air")
                    .map_err(operation_failed)?,
            )
            .map_err(|error| fdo::Error::Failed(error.to_string())),
            Ok(ComponentId::Openvpn) => serde_json::to_string(
                &package_component_state("openvpn", "openvpn").map_err(operation_failed)?,
            )
            .map_err(|error| fdo::Error::Failed(error.to_string())),
            Ok(_) => mutation_unavailable(),
            Err(error) => Err(fdo::Error::InvalidArgs(error.to_string())),
        }
    }

    fn get_service_state(&self, service_id: &str) -> fdo::Result<String> {
        match ServiceId::from_str(service_id) {
            Ok(service_id @ (ServiceId::AirDeviced | ServiceId::V2raya | ServiceId::Rustdesk)) => {
                serde_json::to_string(&services::state(service_id).map_err(operation_failed)?)
                    .map_err(|error| fdo::Error::Failed(error.to_string()))
            }
            Ok(_) => mutation_unavailable(),
            Err(error) => Err(fdo::Error::InvalidArgs(error.to_string())),
        }
    }
}

impl AirSystem {
    fn lock_owner_transaction(&self) -> fdo::Result<MutexGuard<'_, ()>> {
        self.owner_lock.try_lock().map_err(|_| {
            fdo::Error::LimitsExceeded("another Air owner transaction is already running".into())
        })
    }

    fn lock_network_transaction(&self) -> fdo::Result<MutexGuard<'_, ()>> {
        self.network_lock.try_lock().map_err(|_| {
            fdo::Error::LimitsExceeded("another Air network transaction is already running".into())
        })
    }

    fn lock_package_transaction(&self) -> fdo::Result<MutexGuard<'_, ()>> {
        self.package_lock.try_lock().map_err(|_| {
            fdo::Error::LimitsExceeded("another Air package transaction is already running".into())
        })
    }

    fn lock_service_transaction(&self) -> fdo::Result<MutexGuard<'_, ()>> {
        self.service_lock.try_lock().map_err(|_| {
            fdo::Error::LimitsExceeded("another Air service transaction is already running".into())
        })
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let args = Args::parse();

    if args.check {
        let result = query_running_service().unwrap_or_else(|_| {
            let mut unavailable = health();
            unavailable.dbus_ready = false;
            unavailable
        });
        println!("{}", serde_json::to_string(&result)?);
        return Ok(());
    }

    if let Some(action) = args.package_worker {
        if current_uid() != Some(0) {
            bail!("the Air package worker must run as root under systemd")
        }
        match action {
            PackageWorkerAction::Install => packages::install(
                args.manifest_version
                    .context("--manifest-version is required for package installation")?,
            ),
            PackageWorkerAction::Rollback => packages::rollback(),
        }?;
        return Ok(());
    }

    if let Some(action) = args.component_worker {
        if current_uid() != Some(0) {
            bail!("the Air component worker must run as root under systemd")
        }
        let component_id = ComponentId::from_str(
            args.component_id
                .as_deref()
                .context("--component-id is required for the component worker")?,
        )?;
        match action {
            ComponentWorkerAction::Install => components::install(
                component_id,
                args.manifest_version
                    .context("--manifest-version is required for component installation")?,
            ),
            ComponentWorkerAction::Remove => {
                components::remove(component_id, args.preserve_user_data)
            }
        }?;
        return Ok(());
    }

    if args.self_remove_worker {
        if current_uid() != Some(0) {
            bail!("the Air self-removal worker must run as root under systemd")
        }
        self_remove(args.purge_system_data)?;
        return Ok(());
    }

    if let Some(transaction_id) = args.network_rollback.as_deref() {
        if current_uid() != Some(0) {
            bail!("the Air network rollback worker must run as root under systemd")
        }
        network::rollback_unattended(transaction_id)?;
        return Ok(());
    }

    if let Some(path) = args.validate_request.as_deref() {
        validate_request(&args, path)?;
        return Ok(());
    }

    if current_uid() != Some(0) {
        bail!("air-sysd production service must run as root under systemd")
    }

    let connection = Connection::system().context("cannot connect to the system D-Bus")?;
    connection
        .object_server()
        .at(
            AIR_SYSTEM_OBJECT_PATH,
            AirSystem {
                owner_lock: Mutex::new(()),
                network_lock: Mutex::new(()),
                package_lock: Mutex::new(()),
                service_lock: Mutex::new(()),
            },
        )
        .context("cannot register the Air system D-Bus object")?;
    connection
        .request_name(AIR_SYSTEM_BUS_NAME)
        .context("cannot own the Air system D-Bus name")?;

    tracing::info!(
        bus_name = AIR_SYSTEM_BUS_NAME,
        object_path = AIR_SYSTEM_OBJECT_PATH,
        interface = AIR_SYSTEM_INTERFACE,
        "air-sysd D-Bus service is ready"
    );
    loop {
        thread::park();
    }
}

fn validate_request(args: &Args, path: &Path) -> Result<()> {
    let request: PrivilegedRequest = serde_json::from_slice(
        &fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .context("request is not a supported structured Air method")?;
    authorize_privileged(AuthorizationContext {
        subject_uid: args.subject_uid.context("--subject-uid is required")?,
        owner_uid: args.owner_uid.context("--owner-uid is required")?,
        active_session: args.active_session,
        local_session: args.local_session,
        polkit_authorized: args.polkit_authorized,
    })?;
    println!("{}", serde_json::to_string_pretty(&request)?);
    Ok(())
}

fn query_running_service() -> Result<SystemHealth> {
    let connection = Connection::system()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy.call("GetSystemHealth", &())?;
    serde_json::from_str(&json).context("air-sysd returned invalid health JSON")
}

fn health() -> SystemHealth {
    let mut health = SystemHealth::new(env!("CARGO_PKG_VERSION"), current_uid());
    health.owner_backend_ready = owner::backend_ready();
    health.registered_owner_uid = owner::state()
        .ok()
        .flatten()
        .map(|registration| registration.owner_uid);
    health.ubuntu_packages_backend_ready = packages::backend_ready();
    health.ubuntu_packages_installed = packages::state()
        .map(|state| state.installed)
        .unwrap_or(false);
    health.system_services_backend_ready = services::backend_ready();
    health.component_backend_ready = components::backend_ready();
    health.active_manifest_epoch = components::active_epoch();
    health.network_backend_ready = network::backend_ready();
    health.mutation_backend_ready = health.ubuntu_packages_backend_ready
        && health.system_services_backend_ready
        && health.component_backend_ready
        && health.owner_backend_ready
        && health.registered_owner_uid.is_some()
        && health.network_backend_ready;
    health
}

fn run_package_worker(action: PackageWorkerAction, manifest_version: Option<u64>) -> Result<()> {
    let executable = std::env::current_exe().context("cannot locate the air-sysd executable")?;
    let action_name = match action {
        PackageWorkerAction::Install => "install",
        PackageWorkerAction::Rollback => "rollback",
    };
    let unit_name = format!(
        "infinimesh-air-packages-{action_name}-{}",
        std::process::id()
    );
    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--quiet",
        "--wait",
        "--pipe",
        "--collect",
        "--service-type=exec",
        "--property=NoNewPrivileges=yes",
        "--property=PrivateTmp=yes",
        "--property=ProtectHome=yes",
        "--property=UMask=0077",
        "--property=TimeoutStartSec=30min",
        "--unit",
        &unit_name,
    ]);
    command
        .arg(executable)
        .args(["--package-worker", action_name]);
    if let Some(version) = manifest_version {
        command.args(["--manifest-version", &version.to_string()]);
    }
    let status = command
        .status()
        .context("cannot start Air package worker")?;
    if !status.success() {
        bail!("Air package worker failed with {status}")
    }
    Ok(())
}

fn run_component_worker(
    action: ComponentWorkerAction,
    component_id: ComponentId,
    manifest_version: Option<u64>,
    preserve_user_data: bool,
) -> Result<()> {
    let executable = std::env::current_exe().context("cannot locate the air-sysd executable")?;
    let action_name = match action {
        ComponentWorkerAction::Install => "install",
        ComponentWorkerAction::Remove => "remove",
    };
    let component_name = component_wire_id(component_id)?;
    let unit_name = format!(
        "infinimesh-air-component-{action_name}-{}-{}",
        component_name.replace('_', "-"),
        std::process::id()
    );
    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--quiet",
        "--wait",
        "--pipe",
        "--collect",
        "--service-type=exec",
        "--property=PrivateTmp=yes",
        "--property=ProtectHome=yes",
        "--property=UMask=0077",
        "--property=TimeoutStartSec=45min",
        "--unit",
        &unit_name,
    ]);
    command.arg(executable).args([
        "--component-worker",
        action_name,
        "--component-id",
        component_name,
    ]);
    if let Some(version) = manifest_version {
        command.args(["--manifest-version", &version.to_string()]);
    }
    if preserve_user_data {
        command.arg("--preserve-user-data");
    }
    let status = command
        .status()
        .context("cannot start Air component worker")?;
    if !status.success() {
        bail!("Air component worker failed with {status}")
    }
    Ok(())
}

fn schedule_self_remove(purge_system_data: bool) -> Result<()> {
    let executable = std::env::current_exe().context("cannot locate the air-sysd executable")?;
    let unit_name = format!("infinimesh-air-self-remove-{}", std::process::id());
    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--quiet",
        "--collect",
        "--on-active=2s",
        "--property=PrivateTmp=yes",
        "--property=ProtectHome=yes",
        "--property=UMask=0077",
        "--property=TimeoutStartSec=30min",
        "--unit",
        &unit_name,
    ]);
    command.arg(executable).arg("--self-remove-worker");
    if purge_system_data {
        command.arg("--purge-system-data");
    }
    let status = command
        .status()
        .context("cannot schedule Air package removal")?;
    if !status.success() {
        bail!("systemd could not schedule Air package removal: {status}")
    }
    Ok(())
}

fn self_remove(purge_system_data: bool) -> Result<()> {
    let action = if purge_system_data { "purge" } else { "remove" };
    let status = Command::new("/usr/bin/apt-get")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .args([action, "-y", "infinimesh-air"])
        .status()
        .context("cannot start Air package removal")?;
    if !status.success() {
        bail!("Air package removal failed with {status}")
    }
    if purge_system_data {
        for path in [
            "/etc/infinimesh-air",
            "/var/lib/infinimesh-air",
            "/var/cache/infinimesh-air",
            "/opt/infinimesh-air",
        ] {
            match fs::remove_dir_all(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).with_context(|| format!("cannot purge {path}")),
            }
        }
    }
    Ok(())
}

fn package_component_state(component_id: &str, package: &str) -> Result<air_core::ComponentState> {
    let output = Command::new("/usr/bin/dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}", package])
        .output()
        .with_context(|| format!("cannot inspect package {package}"))?;
    let version = if output.status.success() {
        let value = String::from_utf8_lossy(&output.stdout);
        value
            .trim()
            .split_once('\t')
            .and_then(|(status, version)| (status == "ii ").then(|| version.to_owned()))
    } else {
        None
    };
    Ok(air_core::ComponentState {
        schema: 1,
        component_id: component_id.into(),
        available: true,
        required: true,
        installed: version.is_some(),
        managed_by_air: component_id == "air_packages",
        manifest_version: None,
        versions: [(package.into(), version)].into_iter().collect(),
    })
}

fn component_wire_id(component_id: ComponentId) -> Result<&'static str> {
    match component_id {
        ComponentId::ChatgptDesktop => Ok("chatgpt_desktop"),
        ComponentId::CodexCli => Ok("codex_cli"),
        ComponentId::ClaudeDesktop => Ok("claude_desktop"),
        ComponentId::ClaudeCode => Ok("claude_code"),
        ComponentId::CcSwitch => Ok("cc_switch"),
        ComponentId::HappyInfinimesh => Ok("happy_infinimesh"),
        ComponentId::V2raya => Ok("v2raya"),
        ComponentId::V2rayCore => Ok("v2ray_core"),
        ComponentId::RimeIce => Ok("rime_ice"),
        ComponentId::Rustdesk => Ok("rustdesk"),
        _ => bail!("component is not handled by the third-party worker"),
    }
}

fn authorize_system_mutation(header: &Header<'_>) -> fdo::Result<()> {
    authorize_owner_bound(header)?;
    authorize_polkit(header, "com.infinimesh.air.manage-system")
}

fn authorize_network_mutation(header: &Header<'_>) -> fdo::Result<u32> {
    let owner_uid = authorize_owner_bound(header)?;
    authorize_polkit(header, "com.infinimesh.air.manage-network")?;
    Ok(owner_uid)
}

fn authorize_owner_bound(header: &Header<'_>) -> fdo::Result<u32> {
    let subject_uid = caller_uid(header)?;
    let owner_uid = owner::state()
        .map_err(operation_failed)?
        .ok_or_else(|| {
            fdo::Error::AccessDenied(
                "this Air device has no registered local owner; run airctl init first".into(),
            )
        })?
        .owner_uid;
    validate_registered_owner(subject_uid, owner_uid)?;
    Ok(owner_uid)
}

fn caller_uid(header: &Header<'_>) -> fdo::Result<u32> {
    let sender = header
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("D-Bus caller identity is unavailable".into()))?;
    let connection = Connection::system()
        .map_err(|error| fdo::Error::Failed(format!("cannot connect to system D-Bus: {error}")))?;
    let proxy = zbus::blocking::fdo::DBusProxy::new(&connection)
        .map_err(|error| fdo::Error::Failed(format!("cannot inspect D-Bus caller: {error}")))?;
    proxy
        .get_connection_unix_user(sender.clone().into())
        .map_err(|error| {
            fdo::Error::AccessDenied(format!("cannot resolve D-Bus caller UID: {error}"))
        })
}

fn validate_owner_registration(caller_uid: u32, requested_uid: u32) -> fdo::Result<()> {
    if caller_uid == 0 || requested_uid == 0 {
        return Err(fdo::Error::AccessDenied(
            "the Air owner must be a non-root desktop user".into(),
        ));
    }
    if caller_uid != requested_uid {
        return Err(fdo::Error::AccessDenied(
            "a process may only register its own Unix UID as the Air owner".into(),
        ));
    }
    Ok(())
}

fn validate_registered_owner(caller_uid: u32, owner_uid: u32) -> fdo::Result<()> {
    if caller_uid != owner_uid {
        return Err(fdo::Error::AccessDenied(
            "the D-Bus caller does not match the registered Air owner UID".into(),
        ));
    }
    Ok(())
}

fn authorize_polkit(header: &Header<'_>, action_id: &str) -> fdo::Result<()> {
    let sender = header
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("D-Bus caller identity is unavailable".into()))?;
    let status = Command::new("/usr/bin/pkcheck")
        .args([
            "--action-id",
            action_id,
            "--system-bus-name",
            sender.as_str(),
            "--allow-user-interaction",
        ])
        .status()
        .map_err(|error| fdo::Error::Failed(format!("cannot start polkit check: {error}")))?;
    if !status.success() {
        return Err(fdo::Error::AccessDenied(
            "an active local administrator did not authorize this operation".into(),
        ));
    }
    Ok(())
}

fn operation_failed(error: anyhow::Error) -> fdo::Error {
    fdo::Error::Failed(error.to_string())
}

fn mutation_unavailable<T>() -> fdo::Result<T> {
    Err(fdo::Error::NotSupported(
        "the structured system mutation backend is not connected".into(),
    ))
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
    use super::*;

    #[test]
    fn health_reports_transport_and_mutation_readiness_separately() {
        let health = health();
        assert!(health.dbus_ready);
        assert!(!health.mutation_backend_ready);
        assert_eq!(
            health.ubuntu_packages_installed,
            packages::state()
                .map(|state| state.installed)
                .unwrap_or(false)
        );
        assert_eq!(
            health.system_services_backend_ready,
            services::backend_ready()
        );
        assert!(!health.accepts_shell);
    }

    #[test]
    fn mutation_methods_fail_closed() {
        let error = mutation_unavailable::<()>().unwrap_err();
        assert!(matches!(error, fdo::Error::NotSupported(_)));
    }

    #[test]
    fn owner_registration_is_bound_to_the_non_root_caller() {
        assert!(validate_owner_registration(1000, 1000).is_ok());
        assert!(validate_owner_registration(1000, 1001).is_err());
        assert!(validate_owner_registration(0, 0).is_err());
    }

    #[test]
    fn system_mutations_are_bound_to_the_registered_owner() {
        assert!(validate_registered_owner(1000, 1000).is_ok());
        assert!(validate_registered_owner(1001, 1000).is_err());
    }
}
