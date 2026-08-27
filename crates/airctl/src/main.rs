mod provider_config;
mod state;
mod templates;

use air_core::{
    AIR_SYSTEM_BUS_NAME, AIR_SYSTEM_INTERFACE, AIR_SYSTEM_OBJECT_PATH, ComponentState, HostFacts,
    ManagedServiceState, SystemHealth,
};
use air_diagnostics::{DoctorCheck, DoctorLevel, DoctorReport, redact};
use air_manifest::{ManifestVerifier, SignedManifest, verifying_key_from_bytes};
use air_network::{
    ExplainQuery, ManagedApplication, NetworkPolicy, RuleMatch, TransportProtocol, WhitelistRule,
    normalize_domain,
};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{Read, Seek},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use state::{WorkspaceEntry, WorkspaceStore, config_directory, load_policy, save_policy};
use templates::{
    AirTemplate, GitTemplate, TemplateComponent, TemplateStore, portable_workspace_path,
};

#[derive(Debug, Parser)]
#[command(name = "airctl", version, about = "Infinimesh Air node control")]
struct Cli {
    #[command(subcommand)]
    command: CommandName,
}

#[derive(Debug, Subcommand)]
enum CommandName {
    Init(OutputArgs),
    Status(OutputArgs),
    InstallStatus(OutputArgs),
    Doctor(DoctorArgs),
    Manifest(ManifestArgs),
    Template(TemplateArgs),
    Workspace(WorkspaceArgs),
    Provider(ProviderArgs),
    Network(NetworkArgs),
    Input(InputArgs),
    RemoteDesktop(RemoteDesktopArgs),
    Pair,
    Unpair,
    Update,
    Repair,
    Uninstall(UninstallArgs),
}

#[derive(Debug, Args)]
struct OutputArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct DoctorArgs {
    #[arg(long)]
    json: bool,
    #[arg(long, value_name = "DIRECTORY")]
    bundle: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct ManifestArgs {
    #[command(subcommand)]
    command: ManifestCommand,
}

#[derive(Debug, Subcommand)]
enum ManifestCommand {
    Verify {
        manifest: PathBuf,
        #[arg(long)]
        public_key: PathBuf,
        #[arg(long, default_value_t = 0)]
        minimum_epoch: u64,
        #[arg(long)]
        recovery_mode: bool,
    },
}

#[derive(Debug, Args)]
struct TemplateArgs {
    #[command(subcommand)]
    command: TemplateCommand,
}

#[derive(Debug, Subcommand)]
enum TemplateCommand {
    List(OutputArgs),
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_delimiter = ',')]
        component: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    Capture {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        include_git_identity: bool,
        #[arg(long)]
        include_workspaces: bool,
        #[arg(long)]
        include_network_policy: bool,
        #[arg(long)]
        json: bool,
    },
    Import {
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    Export {
        id: String,
        output: PathBuf,
    },
    Plan {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Apply {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Delete {
        id: String,
    },
}

#[derive(Debug, Args)]
struct WorkspaceArgs {
    #[command(subcommand)]
    command: WorkspaceCommand,
}

#[derive(Debug, Subcommand)]
enum WorkspaceCommand {
    List(OutputArgs),
    Add {
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        json: bool,
    },
    Remove {
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
struct ProviderArgs {
    #[command(subcommand)]
    command: ProviderCommand,
}

#[derive(Debug, Subcommand)]
enum ProviderCommand {
    Status(OutputArgs),
    CodexStatus(OutputArgs),
    ClaudeStatus(OutputArgs),
    ConfigureCodex {
        #[arg(long)]
        json: bool,
    },
    ConfigureClaude {
        #[arg(long)]
        json: bool,
    },
    ApplyPending {
        #[arg(long)]
        json: bool,
    },
    #[command(hide = true)]
    ClaudeKeyHelper,
    Login {
        #[arg(value_enum)]
        provider: ProviderArg,
    },
    OpenCcSwitch,
    Test {
        #[arg(value_enum)]
        provider: ProviderArg,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProviderArg {
    Claude,
    Codex,
}

#[derive(Debug, Args)]
struct NetworkArgs {
    #[command(subcommand)]
    command: NetworkCommand,
}

#[derive(Debug, Subcommand)]
enum NetworkCommand {
    Status(OutputArgs),
    Openvpn {
        #[command(subcommand)]
        command: OpenVpnCommand,
    },
    Whitelist(WhitelistArgs),
    Chain {
        #[command(subcommand)]
        command: ChainCommand,
    },
    Proxy {
        #[command(subcommand)]
        command: ProxyCommand,
    },
    Restore {
        snapshot: String,
    },
}

#[derive(Debug, Subcommand)]
enum OpenVpnCommand {
    Import {
        profile: PathBuf,
        #[arg(long)]
        name: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ChainCommand {
    Status(OutputArgs),
    Up {
        #[arg(long)]
        openvpn: String,
        #[arg(long)]
        v2raya_node: String,
    },
    Down,
}

#[derive(Debug, Subcommand)]
enum ProxyCommand {
    Enable {
        #[arg(long)]
        node: String,
        #[arg(long)]
        transparent: bool,
    },
    Disable,
}

#[derive(Debug, Args)]
struct WhitelistArgs {
    #[command(subcommand)]
    command: WhitelistCommand,
}

#[derive(Debug, Subcommand)]
enum WhitelistCommand {
    List(OutputArgs),
    EnableRustdesk,
    AddDomain(RuleArgs),
    AddCidr(CidrRuleArgs),
    Remove {
        rule_id: String,
    },
    Explain {
        #[arg(long)]
        app: Option<AppArg>,
        #[arg(long, value_name = "HOST:PORT")]
        target: String,
        #[arg(long)]
        protocol: ProtocolArg,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
struct RuleArgs {
    domain: String,
    #[arg(long, value_delimiter = ',', required = true)]
    ports: Vec<u16>,
    #[arg(long)]
    protocol: ProtocolArg,
    #[arg(long)]
    id: Option<String>,
}

#[derive(Debug, Args)]
struct CidrRuleArgs {
    cidr: String,
    #[arg(long, value_delimiter = ',', required = true)]
    ports: Vec<u16>,
    #[arg(long)]
    protocol: ProtocolArg,
    #[arg(long)]
    id: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProtocolArg {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AppArg {
    Rustdesk,
}

#[derive(Debug, Args)]
struct InputArgs {
    #[command(subcommand)]
    command: InputCommand,
}

#[derive(Debug, Subcommand)]
enum InputCommand {
    Status(OutputArgs),
    Repair {
        #[arg(long)]
        replace_existing: bool,
    },
}

#[derive(Debug, Args)]
struct RemoteDesktopArgs {
    #[command(subcommand)]
    command: RemoteDesktopCommand,
}

#[derive(Debug, Subcommand)]
enum RemoteDesktopCommand {
    Status(OutputArgs),
    StartSupport,
    StopSupport,
}

#[derive(Debug, Args)]
struct UninstallArgs {
    #[arg(long)]
    purge_user_data: bool,
    #[arg(long)]
    purge_cc_switch_data: bool,
}

#[derive(Debug, Serialize)]
struct StatusView {
    product: &'static str,
    version: &'static str,
    target: &'static str,
    install_ready: bool,
    blockers: usize,
    warnings: usize,
    system_backend: SystemBackendView,
    components: Vec<ComponentView>,
}

#[derive(Debug, Serialize)]
struct SystemBackendView {
    dbus_ready: bool,
    mutation_backend_ready: bool,
    ubuntu_packages_backend_ready: bool,
    ubuntu_packages_installed: bool,
    system_services_backend_ready: bool,
    component_backend_ready: bool,
    active_manifest_epoch: Option<u64>,
    network_backend_ready: bool,
    owner_backend_ready: bool,
    registered_owner_uid: Option<u32>,
    detail: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct OwnerRegistration {
    schema: u32,
    owner_uid: u32,
    public_key_sha256: String,
    registered_at: u64,
}

#[derive(Debug, Serialize)]
struct ComponentView {
    id: &'static str,
    installed: bool,
    detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagedComponentAction {
    SkipUnavailable,
    AlreadyInstalled,
    Install,
}

const UBUNTU_PACKAGE_PLAN_VERSION: u64 = 2026082501;
const MANAGED_COMPONENT_IDS: [&str; 10] = [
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        CommandName::Init(args) => init_owner(args.json),
        CommandName::Status(args) => print_status(args.json),
        CommandName::InstallStatus(args) => install_status(args.json),
        CommandName::Doctor(args) => doctor(args),
        CommandName::Manifest(args) => manifest(args),
        CommandName::Template(args) => template(args),
        CommandName::Workspace(args) => workspace(args),
        CommandName::Provider(args) => provider(args),
        CommandName::Network(args) => network(args),
        CommandName::Input(args) => input(args),
        CommandName::RemoteDesktop(args) => remote_desktop(args),
        CommandName::Pair | CommandName::Unpair => {
            bail!(
                "pairing requires the Infinimesh Device/Pairing service contract, which is not configured"
            )
        }
        CommandName::Update => bail!(
            "Air update requires the signed Infinimesh APT release channel, which is not configured"
        ),
        CommandName::Repair => repair_stack(),
        CommandName::Uninstall(args) => uninstall_stack(args),
    }
}

fn init_owner(json: bool) -> Result<()> {
    let report = HostFacts::probe().evaluate();
    if !report.can_install() {
        bail!("Air initialization requires a supported Ubuntu 26.04 LTS x86_64 desktop")
    }
    let owner = ensure_local_owner()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&owner)?);
    } else {
        println!(
            "Air device owner registered and verified for local UID {}",
            owner.owner_uid
        );
    }
    Ok(())
}

fn ensure_local_owner() -> Result<OwnerRegistration> {
    let uid = current_uid().context("cannot determine the current Unix UID")?;
    if uid == 0 {
        bail!("airctl init must run as the non-root desktop user")
    }
    if let Some(existing) = query_owner()? {
        if existing.owner_uid == uid {
            return Ok(existing);
        }
        bail!(
            "this Air device is already registered to local UID {}; current UID is {}",
            existing.owner_uid,
            uid
        )
    }

    let connection = zbus::blocking::Connection::system()
        .context("cannot connect to the system D-Bus for owner registration")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let _: () = proxy
        .call("RegisterOwner", &(uid,))
        .context("the local Air owner registration was not authorized")?;
    let owner = query_owner()?.context("air-sysd did not persist the owner registration")?;
    if owner.owner_uid != uid {
        bail!("air-sysd persisted an unexpected owner UID")
    }
    Ok(owner)
}

fn current_uid() -> Option<u32> {
    let output = Command::new("/usr/bin/id").arg("-u").output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().parse().ok())
        .flatten()
}

fn query_owner() -> Result<Option<OwnerRegistration>> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call("GetOwner", &())
        .context("GetOwner D-Bus call failed")?;
    serde_json::from_str(&json).context("air-sysd returned invalid owner JSON")
}

fn template(args: TemplateArgs) -> Result<()> {
    let store = TemplateStore::new(config_directory()?.join("templates"));
    match args.command {
        TemplateCommand::List(output) => print_value(&store.list()?, output.json),
        TemplateCommand::Show { id, json } => print_value(&store.load(&id)?, json),
        TemplateCommand::Create {
            name,
            description,
            component,
            json,
        } => {
            let template = AirTemplate::blank(name, description, &component)?;
            store.save(&template)?;
            print_value(&template, json)
        }
        TemplateCommand::Capture {
            name,
            description,
            include_git_identity,
            include_workspaces,
            include_network_policy,
            json,
        } => {
            ensure_template_capture_platform(&HostFacts::probe())?;
            let components = component_views()
                .into_iter()
                .filter(|component| component.installed)
                .map(|component| TemplateComponent {
                    id: component.id.into(),
                    version: Some(component.detail),
                })
                .collect();
            let git = include_git_identity.then(capture_git).filter(|git| {
                git.user_name.is_some() || git.user_email.is_some() || git.default_branch.is_some()
            });
            let workspaces = if include_workspaces {
                let home = env::var_os("HOME")
                    .map(PathBuf::from)
                    .context("HOME is unavailable")?;
                WorkspaceStore::load()?
                    .workspaces
                    .iter()
                    .filter_map(|workspace| portable_workspace_path(&workspace.path, &home))
                    .collect()
            } else {
                vec![]
            };
            let network_policy = include_network_policy.then(load_policy).transpose()?;
            let template = AirTemplate::captured(
                name,
                description,
                components,
                git,
                workspaces,
                network_policy,
            )?;
            store.save(&template)?;
            print_value(&template, json)
        }
        TemplateCommand::Import { path, json } => {
            let bytes = fs::read(&path)
                .with_context(|| format!("cannot read template file {}", path.display()))?;
            let template = store.import(&bytes)?;
            print_value(&template, json)
        }
        TemplateCommand::Export { id, output } => {
            store.export(&id, &output)?;
            println!("template exported to {}", output.display());
            Ok(())
        }
        TemplateCommand::Plan { id, json } => {
            let template = store.load(&id)?;
            print_value(&template_apply_plan(&template), json)
        }
        TemplateCommand::Apply { id, json } => {
            let template = store.load(&id)?;
            let report = apply_template(&template)?;
            print_value(&report, json)
        }
        TemplateCommand::Delete { id } => {
            store.delete(&id)?;
            println!("template deleted");
            Ok(())
        }
    }
}

#[derive(Debug, Serialize)]
struct TemplateApplyPlan {
    schema: u32,
    template_id: String,
    template_name: String,
    target: &'static str,
    platform_ready: bool,
    actions: Vec<TemplateApplyAction>,
    missing_required_inputs: Vec<String>,
    version_resolution: &'static str,
}

#[derive(Debug, Serialize)]
struct TemplateApplyAction {
    kind: &'static str,
    target: String,
    requires_system_authorization: bool,
}

#[derive(Debug, Serialize)]
struct TemplateApplyReport {
    schema: u32,
    template_id: String,
    template_revision: u32,
    applied_at: u64,
    verified_components: Vec<String>,
    configured_git_keys: Vec<&'static str>,
    registered_workspaces: Vec<PathBuf>,
    network_policy_staged: bool,
    awaiting_local_inputs: Vec<String>,
}

fn template_apply_plan(template: &AirTemplate) -> TemplateApplyPlan {
    let platform_ready = HostFacts::probe().evaluate().can_install();
    let mut actions = Vec::new();
    for component in &template.components {
        actions.push(TemplateApplyAction {
            kind: "component",
            target: component.id.clone(),
            requires_system_authorization: true,
        });
    }
    if let Some(git) = &template.git {
        for (key, value) in [
            ("user.name", &git.user_name),
            ("user.email", &git.user_email),
            ("init.defaultBranch", &git.default_branch),
        ] {
            if value.is_some() {
                actions.push(TemplateApplyAction {
                    kind: "git_configuration",
                    target: key.into(),
                    requires_system_authorization: false,
                });
            }
        }
    }
    actions.extend(
        template
            .workspaces
            .iter()
            .map(|workspace| TemplateApplyAction {
                kind: "workspace",
                target: workspace.relative_path.clone(),
                requires_system_authorization: false,
            }),
    );
    if template.network_policy.is_some() {
        actions.push(TemplateApplyAction {
            kind: "network_policy",
            target: "staged local policy".into(),
            requires_system_authorization: false,
        });
    }
    TemplateApplyPlan {
        schema: 1,
        template_id: template.id.clone(),
        template_name: template.name.clone(),
        target: templates::TEMPLATE_TARGET,
        platform_ready,
        actions,
        missing_required_inputs: template
            .required_inputs
            .iter()
            .filter(|input| input.required)
            .map(|input| input.label.clone())
            .collect(),
        version_resolution: "component versions are resolved only from the active signed compatibility manifest",
    }
}

fn apply_template(template: &AirTemplate) -> Result<TemplateApplyReport> {
    template.validate()?;
    let plan = template_apply_plan(template);
    if !plan.platform_ready {
        bail!("template application requires Ubuntu 26.04 LTS Desktop x86_64")
    }
    if !plan.missing_required_inputs.is_empty() {
        bail!(
            "template requires local input before application: {}",
            plan.missing_required_inputs.join(", ")
        )
    }

    let mut verified_components = Vec::new();
    if !template.components.is_empty() {
        ensure_local_owner()?;
        if !query_managed_component_state("ubuntu_packages")?.installed {
            install_system_component("ubuntu_packages", UBUNTU_PACKAGE_PLAN_VERSION)?;
        }
        if !query_managed_component_state("ubuntu_packages")?.installed {
            bail!("Ubuntu package foundation did not pass independent verification")
        }
        verified_components.push("ubuntu_packages".into());

        let managed = template_managed_component_ids(template);
        if !managed.is_empty() {
            let epoch = query_system_health()?.active_manifest_epoch.context(
                "template components cannot be installed because no signed compatibility manifest is active",
            )?;
            for component in managed {
                let state = query_managed_component_state(component)?;
                match managed_component_action(&state)? {
                    ManagedComponentAction::SkipUnavailable => continue,
                    ManagedComponentAction::AlreadyInstalled => {}
                    ManagedComponentAction::Install => {
                        install_system_component(component, epoch)?;
                    }
                }
                if !query_managed_component_state(component)?.installed {
                    bail!("template component {component} failed independent verification")
                }
                verified_components.push(component.into());
            }
        }
    }

    let configured_git_keys = apply_template_git(template.git.as_ref())?;
    let registered_workspaces = apply_template_workspaces(&template.workspaces)?;
    let network_policy_staged = if let Some(policy) = &template.network_policy {
        policy.validate()?;
        save_policy(policy)?;
        true
    } else {
        false
    };
    let report = TemplateApplyReport {
        schema: 1,
        template_id: template.id.clone(),
        template_revision: template.revision,
        applied_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        verified_components,
        configured_git_keys,
        registered_workspaces,
        network_policy_staged,
        awaiting_local_inputs: template
            .components
            .iter()
            .filter_map(|component| match component.id.as_str() {
                "claude" | "codex" | "cc_switch" => Some(component.id.clone()),
                "v2raya" | "openvpn" => Some(format!("{} configuration", component.id)),
                _ => None,
            })
            .collect(),
    };
    let application_id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = config_directory()?.join(format!(
        "template-applications/{}-{application_id}.json",
        template.id
    ));
    state::write_private_atomic(&path, &serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

fn template_managed_component_ids(template: &AirTemplate) -> Vec<&'static str> {
    let mut ids = std::collections::BTreeSet::new();
    for component in &template.components {
        let mapped: &[&str] = match component.id.as_str() {
            "claude" => &["claude_desktop", "claude_code"],
            "codex" => &["chatgpt_desktop", "codex_cli"],
            "cc_switch" => &["cc_switch"],
            "happy" => &["happy_infinimesh"],
            "v2raya" => &["v2raya", "v2ray_core"],
            "rime" => &["rime_ice"],
            "rustdesk" => &["rustdesk"],
            "openvpn" | "ibus" => &[],
            _ => &[],
        };
        ids.extend(mapped.iter().copied());
    }
    ids.into_iter().collect()
}

fn managed_component_action(state: &ComponentState) -> Result<ManagedComponentAction> {
    if state.required_but_unavailable() {
        bail!(
            "required component {} is unavailable in the active manifest",
            state.component_id
        )
    }
    if !state.available {
        Ok(ManagedComponentAction::SkipUnavailable)
    } else if state.installed {
        Ok(ManagedComponentAction::AlreadyInstalled)
    } else {
        Ok(ManagedComponentAction::Install)
    }
}

fn apply_template_git(git: Option<&GitTemplate>) -> Result<Vec<&'static str>> {
    let Some(git) = git else {
        return Ok(vec![]);
    };
    let mut configured = Vec::new();
    for (key, value) in [
        ("user.name", git.user_name.as_deref()),
        ("user.email", git.user_email.as_deref()),
        ("init.defaultBranch", git.default_branch.as_deref()),
    ] {
        let Some(value) = value else {
            continue;
        };
        let status = Command::new("/usr/bin/git")
            .args(["config", "--global", key, value])
            .status()
            .with_context(|| format!("cannot configure Git key {key}"))?;
        if !status.success() {
            bail!("Git rejected template key {key}")
        }
        configured.push(key);
    }
    Ok(configured)
}

fn apply_template_workspaces(workspaces: &[templates::TemplateWorkspace]) -> Result<Vec<PathBuf>> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")?;
    let home =
        fs::canonicalize(home).context("cannot resolve the current user's home directory")?;
    let mut store = WorkspaceStore::load()?;
    let mut registered = Vec::new();
    for workspace in workspaces {
        let path = create_workspace_below_home(&home, &workspace.relative_path)?;
        store.add(WorkspaceEntry::from_path(path.clone())?)?;
        registered.push(path);
    }
    store.save()?;
    Ok(registered)
}

fn create_workspace_below_home(home: &std::path::Path, relative: &str) -> Result<PathBuf> {
    let home = fs::canonicalize(home).context("cannot resolve the Workspace home boundary")?;
    let mut current = home.clone();
    for component in std::path::Path::new(relative).components() {
        let std::path::Component::Normal(name) = component else {
            bail!("template Workspace path is not normalized")
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                bail!("template Workspace path contains a symbolic link")
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => bail!("template Workspace path collides with a non-directory"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    let resolved = fs::canonicalize(&current)?;
    if !resolved.starts_with(&home) || resolved == home {
        bail!("template Workspace escaped the current user's home directory")
    }
    Ok(resolved)
}

fn ensure_template_capture_platform(facts: &HostFacts) -> Result<()> {
    if facts.evaluate().matches_target_platform() {
        return Ok(());
    }

    let version = if facts.version_id.is_empty() {
        "unknown"
    } else {
        &facts.version_id
    };
    bail!(
        "template capture is only available on Ubuntu 26.04 LTS x86_64; detected {} {} {}",
        facts.os_id,
        version,
        facts.architecture
    )
}

fn capture_git() -> GitTemplate {
    GitTemplate {
        user_name: git_global_value("user.name"),
        user_email: git_global_value("user.email"),
        default_branch: git_global_value("init.defaultBranch"),
    }
}

fn git_global_value(key: &str) -> Option<String> {
    let output = Command::new("git")
        .args(["config", "--global", "--get", key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!value.is_empty() && value.chars().count() <= 160).then_some(value)
}

fn print_status(json: bool) -> Result<()> {
    let report = HostFacts::probe().evaluate();
    let system_backend = system_backend_view();
    let view = StatusView {
        product: "Infinimesh Air",
        version: env!("CARGO_PKG_VERSION"),
        target: "ubuntu-26.04-amd64",
        install_ready: report.can_install(),
        blockers: report.blockers().count(),
        warnings: report
            .findings
            .iter()
            .filter(|finding| finding.level == air_core::CheckLevel::Warn)
            .count(),
        system_backend,
        components: component_views(),
    };
    print_value(&view, json)
}

fn install_status(json: bool) -> Result<()> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("HOME and XDG_DATA_HOME are unavailable")?;
    let path = base.join("infinimesh-air/automatic-install.json");
    let value = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
            .with_context(|| format!("invalid automatic install status at {}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({
            "schema": 1,
            "status": "not_started",
            "phase": "preflight",
            "detail": "air-agentd has not recorded an automatic installation attempt"
        }),
        Err(error) => return Err(error.into()),
    };
    print_value(&value, json)
}

fn repair_stack() -> Result<()> {
    let preflight = HostFacts::probe().evaluate();
    if !preflight.can_install() {
        bail!("repair is blocked because the host does not satisfy the Air platform preflight")
    }
    ensure_local_owner()?;
    let health = query_system_health()?;
    if !health.ubuntu_packages_installed {
        install_system_component("ubuntu_packages", UBUNTU_PACKAGE_PLAN_VERSION)?;
    }
    let epoch = health.active_manifest_epoch.context(
        "repair cannot install third-party components because no signed compatibility manifest is active",
    )?;
    let mut v2raya_available = false;
    for component in MANAGED_COMPONENT_IDS {
        let state = query_managed_component_state(component)?;
        v2raya_available |= component == "v2raya" && state.available;
        if managed_component_action(&state)? == ManagedComponentAction::Install {
            install_system_component(component, epoch)?;
        }
    }
    if v2raya_available {
        set_system_service_state("v2raya", true, true)?;
    }
    let status = Command::new("/usr/bin/systemctl")
        .args(["--user", "restart", "air-agentd.service"])
        .status()
        .context("cannot restart air-agentd after repair")?;
    if !status.success() {
        bail!("component repair completed but air-agentd restart failed with {status}")
    }
    println!("Air component repair completed and automatic user configuration resumed");
    Ok(())
}

fn uninstall_stack(args: UninstallArgs) -> Result<()> {
    if query_system_health().is_err() {
        bail!("uninstall cannot continue because air-sysd is offline")
    }
    let _ = set_system_service_state("v2raya", false, false);
    for component in MANAGED_COMPONENT_IDS.into_iter().rev() {
        let state = query_managed_component_state(component)?;
        if state.installed && state.managed_by_air {
            remove_system_component(component, true)?;
        }
    }
    let ubuntu = query_managed_component_state("ubuntu_packages")?;
    if ubuntu.managed_by_air {
        remove_system_component("ubuntu_packages", true)?;
    }
    if args.purge_user_data {
        purge_local_directory(&user_data_root()?.join("infinimesh-air"))?;
        purge_local_directory(&user_config_root()?.join("infinimesh-air"))?;
    }
    if args.purge_cc_switch_data {
        purge_local_directory(&user_data_root()?.join("cc-switch"))?;
        purge_local_directory(&user_config_root()?.join("cc-switch"))?;
    }
    remove_system_component("air_packages", true)?;
    println!("Air removal was scheduled; device identity and Workspace contents are preserved");
    Ok(())
}

fn user_config_root() -> Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("HOME and XDG_CONFIG_HOME are unavailable")
}

fn user_data_root() -> Result<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("HOME and XDG_DATA_HOME are unavailable")
}

fn purge_local_directory(path: &std::path::Path) -> Result<()> {
    if !path.is_absolute() || path.components().count() < 4 {
        bail!("refusing to purge an unsafe local path: {}", path.display())
    }
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("cannot purge {}", path.display())),
    }
}

fn doctor(args: DoctorArgs) -> Result<()> {
    let preflight = HostFacts::probe().evaluate();
    let mut report = DoctorReport::from_preflight(&preflight);
    report.extend(
        component_views().into_iter().map(|component| DoctorCheck {
            code: format!("component.{}", component.id),
            level: if component.installed {
                DoctorLevel::Pass
            } else {
                DoctorLevel::Unavailable
            },
            summary: component.detail,
            remediation: (!component.installed)
                .then(|| "Install from a verified compatibility manifest.".into()),
        }),
    );
    report.extend(system_backend_checks());

    let json = report.redacted_json()?;
    if let Some(directory) = args.bundle {
        fs::create_dir_all(&directory).with_context(|| {
            format!("cannot create diagnostic directory {}", directory.display())
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        }
        let destination = directory.join("doctor.json");
        state::write_private_atomic(&destination, json.as_bytes())?;
        write_diagnostic_metadata(&directory)?;
        write_diagnostic_services(&directory)?;
        write_diagnostic_journal(&directory, false)?;
        write_diagnostic_journal(&directory, true)?;
        eprintln!(
            "redacted diagnostic bundle written to {}",
            directory.display()
        );
    }
    if args.json {
        println!("{json}");
    } else {
        println!("Infinimesh Air Doctor");
        for check in &report.checks {
            println!("{:?}\t{}\t{}", check.level, check.code, check.summary);
        }
        println!("install_ready={}", report.install_ready);
    }
    Ok(())
}

const SYSTEM_DIAGNOSTIC_UNITS: [&str; 2] = ["air-sysd.service", "air-deviced.service"];
const USER_DIAGNOSTIC_UNITS: [&str; 1] = ["air-agentd.service"];

fn write_diagnostic_metadata(directory: &std::path::Path) -> Result<()> {
    let metadata = serde_json::json!({
        "schema": 1,
        "generated_at": chrono::Utc::now(),
        "product": "Infinimesh Air",
        "version": env!("CARGO_PKG_VERSION"),
        "target": "ubuntu-26.04-amd64",
        "privacy_exclusions": [
            "Provider and CC Switch credentials or configuration",
            "OpenVPN profiles, private keys and v2rayA subscriptions",
            "RustDesk identifiers, passwords and desktop content",
            "Rime user dictionaries",
            "Workspace files and Agent session payloads"
        ]
    });
    let json = redact(&serde_json::to_string_pretty(&metadata)?);
    state::write_private_atomic(&directory.join("metadata.json"), json.as_bytes())
}

fn write_diagnostic_services(directory: &std::path::Path) -> Result<()> {
    let system = ["air_deviced", "v2raya", "rustdesk"]
        .into_iter()
        .map(|id| {
            let state = query_system_service_state(id);
            serde_json::json!({
                "id": id,
                "state": state.ok(),
            })
        })
        .collect::<Vec<_>>();
    let user = ["air-agentd.service", "happy-infinimesh.service"]
        .into_iter()
        .map(|unit| {
            serde_json::json!({
                "unit": unit,
                "active_state": user_unit_property(unit, "ActiveState").ok(),
                "unit_file_state": user_unit_property(unit, "UnitFileState").ok(),
            })
        })
        .collect::<Vec<_>>();
    let value = serde_json::json!({
        "schema": 1,
        "system": system,
        "user": user,
    });
    let json = redact(&serde_json::to_string_pretty(&value)?);
    state::write_private_atomic(&directory.join("services.json"), json.as_bytes())
}

fn write_diagnostic_journal(directory: &std::path::Path, user: bool) -> Result<()> {
    let units = if user {
        USER_DIAGNOSTIC_UNITS.as_slice()
    } else {
        SYSTEM_DIAGNOSTIC_UNITS.as_slice()
    };
    let mut command = Command::new("/usr/bin/journalctl");
    if user {
        command.arg("--user");
    }
    command.args(["--no-pager", "--lines=500", "--output=short-iso"]);
    for unit in units {
        command.args(["--unit", unit]);
    }
    let output = command.output();
    let contents = match output {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).into_owned()
        }
        Ok(output) => format!("journal unavailable (exit status {})\n", output.status),
        Err(error) => format!("journal unavailable ({error})\n"),
    };
    let filename = if user {
        "journal-user.log"
    } else {
        "journal-system.log"
    };
    state::write_private_atomic(&directory.join(filename), redact(&contents).as_bytes())
}

fn manifest(args: ManifestArgs) -> Result<()> {
    match args.command {
        ManifestCommand::Verify {
            manifest,
            public_key,
            minimum_epoch,
            recovery_mode,
        } => {
            let signed: SignedManifest = serde_json::from_slice(
                &fs::read(&manifest)
                    .with_context(|| format!("cannot read {}", manifest.display()))?,
            )
            .context("manifest envelope is not valid JSON")?;
            let key = decode_public_key(&fs::read(&public_key)?)?;
            let verified = ManifestVerifier::new(verifying_key_from_bytes(&key)?, minimum_epoch)
                .with_recovery_mode(recovery_mode)
                .verify(&signed)?;
            println!("{}", serde_json::to_string_pretty(&verified)?);
            Ok(())
        }
    }
}

fn workspace(args: WorkspaceArgs) -> Result<()> {
    let mut store = WorkspaceStore::load()?;
    match args.command {
        WorkspaceCommand::List(output) => print_value(&store, output.json),
        WorkspaceCommand::Add { path, json } => {
            let canonical = fs::canonicalize(&path)
                .with_context(|| format!("workspace path does not exist: {}", path.display()))?;
            if !canonical.is_dir() {
                bail!("workspace must be a directory")
            }
            let entry = WorkspaceEntry::from_path(canonical)?;
            store.add(entry.clone())?;
            store.save()?;
            print_value(&entry, json)
        }
        WorkspaceCommand::Create { name, json } => {
            let name = validate_workspace_name(&name)?;
            let home = env::var_os("HOME")
                .map(PathBuf::from)
                .context("HOME is unavailable")?;
            let path = create_workspace_below_home(&home, &format!("Air Workspaces/{name}"))?;
            let entry = WorkspaceEntry::from_path(path)?;
            store.add(entry.clone())?;
            store.save()?;
            print_value(&entry, json)
        }
        WorkspaceCommand::Remove { path, json } => {
            if !path.is_absolute() {
                bail!("Workspace removal requires the exact absolute path stored by Air")
            }
            let removed = store
                .remove(&path)
                .context("the requested Workspace is not authorized by Air")?;
            store.save()?;
            print_value(&removed, json)
        }
    }
}

fn validate_workspace_name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 64
        || value.contains(['/', '\\'])
        || value.chars().any(char::is_control)
        || matches!(value, "." | "..")
    {
        bail!("Workspace name must be 1-64 characters without slashes or control characters")
    }
    Ok(value)
}

fn provider(args: ProviderArgs) -> Result<()> {
    match args.command {
        ProviderCommand::Status(output) => {
            let components = component_views()
                .into_iter()
                .filter(|component| matches!(component.id, "claude" | "codex" | "cc_switch"))
                .collect::<Vec<_>>();
            let value = serde_json::json!({
                "components": components,
                "codex_configuration": provider_config::configuration_status()?,
                "claude_configuration": provider_config::claude_configuration_status()?,
                "configuration_metadata": provider_configuration_metadata()?,
                "privacy": "Air manages only user-selected Codex and Claude Code defaults; API keys remain in GNOME Keyring and CC Switch contents are not read"
            });
            print_value(&value, output.json)
        }
        ProviderCommand::CodexStatus(output) => {
            print_value(&provider_config::configuration_status()?, output.json)
        }
        ProviderCommand::ClaudeStatus(output) => print_value(
            &provider_config::claude_configuration_status()?,
            output.json,
        ),
        ProviderCommand::ConfigureCodex { json } => {
            let input = provider_config::read_configure_input()?;
            print_value(&provider_config::configure_codex(input)?, json)
        }
        ProviderCommand::ConfigureClaude { json } => {
            let input = provider_config::read_claude_configure_input()?;
            print_value(&provider_config::configure_claude(input)?, json)
        }
        ProviderCommand::ApplyPending { json } => {
            print_value(&provider_config::apply_pending_configurations()?, json)
        }
        ProviderCommand::ClaudeKeyHelper => provider_config::write_claude_api_key(),
        ProviderCommand::Login { provider } => launch_provider_login(provider),
        ProviderCommand::OpenCcSwitch => launch_desktop_command("cc-switch", &[]),
        ProviderCommand::Test { provider, json } => {
            let value = test_provider(provider)?;
            print_value(&value, json)
        }
    }
}

#[derive(Debug, Serialize)]
struct SensitiveConfigurationMetadata {
    id: &'static str,
    path: PathBuf,
    exists: bool,
    file_type: &'static str,
    mode: Option<u32>,
    size: Option<u64>,
    modified_at: Option<u64>,
    permission_compliant: Option<bool>,
}

fn provider_configuration_metadata() -> Result<Vec<SensitiveConfigurationMetadata>> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")?;
    [
        ("claude_code", home.join(".claude/settings.json"), false),
        (
            "claude_desktop",
            home.join(".config/Claude/claude_desktop_config.json"),
            false,
        ),
        ("codex_cli", home.join(".codex/config.toml"), false),
        ("cc_switch", home.join(".cc-switch"), true),
    ]
    .into_iter()
    .map(|(id, path, expect_directory)| sensitive_metadata(id, path, expect_directory))
    .collect()
}

fn sensitive_metadata(
    id: &'static str,
    path: PathBuf,
    expect_directory: bool,
) -> Result<SensitiveConfigurationMetadata> {
    use std::os::unix::fs::MetadataExt;

    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SensitiveConfigurationMetadata {
                id,
                path,
                exists: false,
                file_type: "missing",
                mode: None,
                size: None,
                modified_at: None,
                permission_compliant: None,
            });
        }
        Err(error) => return Err(error).with_context(|| format!("cannot inspect {id} metadata")),
    };
    let file_type = if metadata.file_type().is_symlink() {
        "symlink"
    } else if metadata.is_dir() {
        "directory"
    } else if metadata.is_file() {
        "file"
    } else {
        "other"
    };
    let mode = metadata.mode() & 0o777;
    let type_matches = if expect_directory {
        metadata.is_dir()
    } else {
        metadata.is_file()
    };
    let permission_compliant = type_matches
        && !metadata.file_type().is_symlink()
        && if expect_directory {
            mode == 0o700
        } else {
            mode == 0o600
        };
    Ok(SensitiveConfigurationMetadata {
        id,
        path,
        exists: true,
        file_type,
        mode: Some(mode),
        size: metadata.is_file().then_some(metadata.len()),
        modified_at: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs()),
        permission_compliant: Some(permission_compliant),
    })
}

#[derive(Debug, Serialize)]
struct ProviderTestResult {
    provider: &'static str,
    reachable: bool,
    detail: &'static str,
}

fn test_provider(provider: ProviderArg) -> Result<ProviderTestResult> {
    let directory =
        tempfile::tempdir().context("cannot create isolated Provider test directory")?;
    let mut output = tempfile::tempfile().context("cannot create Provider test output")?;
    let output_writer = output.try_clone()?;
    let (command, arguments, name) = match provider {
        ProviderArg::Claude => (
            "claude",
            vec![
                "-p",
                "Reply with only AIR_OK.",
                "--output-format",
                "text",
                "--max-turns",
                "1",
                "--permission-mode",
                "dontAsk",
            ],
            "claude",
        ),
        ProviderArg::Codex => (
            "codex",
            vec![
                "exec",
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--color",
                "never",
                "Reply with only AIR_OK.",
            ],
            "codex",
        ),
    };
    let mut child = Command::new(command)
        .args(arguments)
        .current_dir(directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::from(output_writer))
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{name} is not installed or cannot start"))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill()?;
            let _ = child.wait();
            bail!("{name} Provider test timed out after 60 seconds")
        }
        thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        bail!(
            "{name} could not complete a Provider request; check its local CC Switch configuration"
        )
    }
    output.rewind()?;
    let mut response = String::new();
    output.take(64 * 1024).read_to_string(&mut response)?;
    if !response.contains("AIR_OK") {
        bail!("{name} returned a response but the compatibility probe was not recognized")
    }
    Ok(ProviderTestResult {
        provider: name,
        reachable: true,
        detail: "authenticated request completed through the locally configured Provider",
    })
}

fn network(args: NetworkArgs) -> Result<()> {
    match args.command {
        NetworkCommand::Status(output) => {
            let policy = load_policy()?;
            let value = serde_json::json!({
                "policy": policy,
                "runtime": query_network_state()?,
            });
            print_value(&value, output.json)
        }
        NetworkCommand::Whitelist(args) => whitelist(args),
        NetworkCommand::Chain {
            command: ChainCommand::Status(output),
        } => print_value(&query_network_state()?, output.json),
        NetworkCommand::Openvpn {
            command:
                OpenVpnCommand::Import {
                    profile,
                    name,
                    json,
                },
        } => import_openvpn_profile(&profile, &name, json),
        NetworkCommand::Chain {
            command: ChainCommand::Down,
        }
        | NetworkCommand::Proxy {
            command: ProxyCommand::Disable,
        } => deactivate_active_network_mode(),
        NetworkCommand::Restore { snapshot } => restore_network_snapshot(&snapshot),
        NetworkCommand::Chain {
            command: ChainCommand::Up { .. },
        }
        | NetworkCommand::Proxy {
            command: ProxyCommand::Enable { .. },
        } => privileged_not_connected(
            "protected network activation requires the authenticated v2rayA adapter",
        ),
    }
}

fn query_network_state() -> Result<serde_json::Value> {
    let connection = zbus::blocking::Connection::system()
        .context("cannot connect to the system D-Bus for network state")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call("GetNetworkState", &())
        .context("air-sysd could not report the protected network state")?;
    serde_json::from_str(&json).context("air-sysd returned invalid network state JSON")
}

fn deactivate_active_network_mode() -> Result<()> {
    let state = query_network_state()?;
    let Some(transaction_id) = state.get("transaction_id").and_then(|value| value.as_str()) else {
        println!("No Air-managed protected network transaction is active");
        return Ok(());
    };
    call_network_restore("DeactivateNetworkMode", transaction_id)
}

fn restore_network_snapshot(snapshot_id: &str) -> Result<()> {
    call_network_restore("RestoreNetworkSnapshot", snapshot_id)
}

fn call_network_restore(method: &str, transaction_id: &str) -> Result<()> {
    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(Duration::from_secs(2 * 60))
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call(method, &(transaction_id,))
        .context("the locally authorized network rollback did not complete")?;
    let value: serde_json::Value =
        serde_json::from_str(&json).context("air-sysd returned invalid network state JSON")?;
    print_value(&value, true)
}

fn import_openvpn_profile(path: &PathBuf, name: &str, json: bool) -> Result<()> {
    const MAX_PROFILE_BYTES: u64 = 1024 * 1024;
    let metadata = fs::metadata(path)
        .with_context(|| format!("cannot inspect OpenVPN profile {}", path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_PROFILE_BYTES {
        bail!("OpenVPN profile must be a regular file no larger than 1 MiB")
    }
    let contents = fs::read(path)
        .with_context(|| format!("cannot read OpenVPN profile {}", path.display()))?;
    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(Duration::from_secs(2 * 60))
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let profile_json: String = proxy
        .call("ImportOpenVpn", &(contents, name))
        .context("NetworkManager could not import the locally approved OpenVPN profile")?;
    let value: serde_json::Value =
        serde_json::from_str(&profile_json).context("air-sysd returned invalid profile JSON")?;
    print_value(&value, json)
}

fn whitelist(args: WhitelistArgs) -> Result<()> {
    let mut policy = load_policy()?;
    match args.command {
        WhitelistCommand::List(output) => print_value(&policy.direct_whitelist, output.json),
        WhitelistCommand::EnableRustdesk => {
            if !policy
                .direct_whitelist
                .iter()
                .any(|rule| rule.id == "rustdesk-app")
            {
                policy.direct_whitelist.push(WhitelistRule {
                    id: "rustdesk-app".into(),
                    built_in: true,
                    matcher: RuleMatch {
                        application: Some(ManagedApplication::Rustdesk),
                        protocols: [TransportProtocol::Tcp, TransportProtocol::Udp]
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    },
                });
                bump_policy(&mut policy);
                save_policy(&policy)?;
            }
            println!(
                "RustDesk rule staged locally; it is not active until air-sysd receives local polkit approval"
            );
            Ok(())
        }
        WhitelistCommand::AddDomain(rule) => {
            let domain = normalize_domain(&rule.domain)?;
            let id = rule
                .id
                .unwrap_or_else(|| generated_rule_id("domain", &domain));
            policy.direct_whitelist.push(WhitelistRule {
                id,
                built_in: false,
                matcher: RuleMatch {
                    domains: vec![domain],
                    ports: rule.ports,
                    protocols: [rule.protocol.into()].into_iter().collect(),
                    ..Default::default()
                },
            });
            bump_policy(&mut policy);
            save_policy(&policy)?;
            println!(
                "domain rule staged locally; traffic remains protected until locally approved and applied"
            );
            Ok(())
        }
        WhitelistCommand::AddCidr(rule) => {
            let cidr = rule.cidr.parse().context("invalid IPv4/IPv6 CIDR")?;
            let id = rule
                .id
                .unwrap_or_else(|| generated_rule_id("cidr", &rule.cidr));
            policy.direct_whitelist.push(WhitelistRule {
                id,
                built_in: false,
                matcher: RuleMatch {
                    cidrs: vec![cidr],
                    ports: rule.ports,
                    protocols: [rule.protocol.into()].into_iter().collect(),
                    ..Default::default()
                },
            });
            bump_policy(&mut policy);
            save_policy(&policy)?;
            println!(
                "CIDR rule staged locally; traffic remains protected until locally approved and applied"
            );
            Ok(())
        }
        WhitelistCommand::Remove { rule_id } => {
            let before = policy.direct_whitelist.len();
            policy.direct_whitelist.retain(|rule| rule.id != rule_id);
            if before == policy.direct_whitelist.len() {
                bail!("whitelist rule not found: {rule_id}")
            }
            bump_policy(&mut policy);
            save_policy(&policy)?;
            println!("rule removed from the staged local policy");
            Ok(())
        }
        WhitelistCommand::Explain {
            app,
            target,
            protocol,
            json,
        } => {
            let (domain, address, port) = parse_target(&target)?;
            let result = policy.explain(ExplainQuery {
                application: app.map(Into::into),
                domain: domain.as_deref(),
                address,
                port,
                protocol: protocol.into(),
            });
            print_value(&result, json)
        }
    }
}

fn input(args: InputArgs) -> Result<()> {
    match args.command {
        InputCommand::Status(output) => {
            let patch = rime_patch_status()?;
            let managed = rime_managed_counts()?;
            let value = serde_json::json!({
                "ibus": command_version("ibus"),
                "rime_deployer": command_version("rime_deployer"),
                "managed_patch_verified": patch.0,
                "managed_patch_detail": patch.1,
                "managed_base_files": managed.0,
                "preserved_local_base_files": managed.1,
                "note": "Air does not read Rime user dictionaries"
            });
            print_value(&value, output.json)
        }
        InputCommand::Repair { replace_existing } => repair_rime(replace_existing),
    }
}

fn rime_managed_counts() -> Result<(usize, usize)> {
    const MAX_MARKER_BYTES: u64 = 4 * 1024 * 1024;
    let path = user_config_root()?.join("ibus/rime/.infinimesh-air-base.json");
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(error) => return Err(error).context("cannot inspect the Air Rime marker"),
    };
    if !metadata.is_file() || metadata.len() > MAX_MARKER_BYTES {
        bail!("the Air Rime marker is not a bounded regular file")
    }
    let value: serde_json::Value =
        serde_json::from_slice(&fs::read(&path)?).context("the Air Rime marker is invalid")?;
    if !matches!(
        value.get("schema").and_then(|value| value.as_u64()),
        Some(1 | 2)
    ) {
        bail!("the Air Rime marker schema is unsupported")
    }
    let managed = value
        .get("files")
        .and_then(|value| value.as_object())
        .map_or(0, serde_json::Map::len);
    let preserved = value
        .get("preserved")
        .and_then(|value| value.as_object())
        .map_or(0, serde_json::Map::len);
    Ok((managed, preserved))
}

fn repair_rime(replace_existing: bool) -> Result<()> {
    let installed = PathBuf::from("/usr/bin/air-agentd");
    let executable = if installed.is_file() {
        installed
    } else {
        env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join("air-agentd")))
            .filter(|path| path.is_file())
            .context("air-agentd is not installed beside airctl")?
    };
    let mut command = Command::new(executable);
    command.arg("--repair-rime");
    if replace_existing {
        command.arg("--replace-existing-rime");
    }
    let output = command
        .output()
        .context("cannot start the local Rime repair worker")?;
    if !output.status.success() {
        bail!(
            "Rime repair did not complete; existing files were preserved unless replacement was explicitly selected"
        )
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .context("air-agentd returned invalid Rime repair state")?;
    print_value(&value, true)
}

fn rime_patch_status() -> Result<(bool, &'static str)> {
    let path = user_config_root()?.join("ibus/rime/ibus_rime.custom.yaml");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((false, "managed Rime patch is not installed"));
        }
        Err(error) => return Err(error).context("cannot inspect the managed Rime patch"),
    };
    let document: serde_yaml::Value =
        serde_yaml::from_slice(&bytes).context("managed Rime patch is invalid YAML")?;
    let patch = document
        .as_mapping()
        .and_then(|root| root.get(serde_yaml::Value::String("patch".into())))
        .and_then(serde_yaml::Value::as_mapping);
    let matches = [
        ("style/inline_preedit", serde_yaml::Value::Bool(true)),
        (
            "style/preedit_style",
            serde_yaml::Value::String("composition".into()),
        ),
        (
            "style/cursor_type",
            serde_yaml::Value::String("insert".into()),
        ),
    ]
    .into_iter()
    .all(|(key, expected)| {
        patch.and_then(|patch| patch.get(serde_yaml::Value::String(key.into()))) == Some(&expected)
    });
    Ok(if matches {
        (true, "all three managed Rime values are present")
    } else {
        (
            false,
            "one or more managed Rime values are missing or changed",
        )
    })
}

fn remote_desktop(args: RemoteDesktopArgs) -> Result<()> {
    match args.command {
        RemoteDesktopCommand::Status(output) => {
            let desktop = active_desktop_session().ok();
            let system_service = query_system_service_state("rustdesk").ok();
            let value = serde_json::json!({
                "rustdesk": command_version("rustdesk"),
                "session": desktop,
                "system_service_enabled": system_service.as_ref().map(|state| state.enabled),
                "system_service_running": system_service.as_ref().map(|state| state.running),
                "unattended_access": if system_service.as_ref().is_some_and(|state| state.enabled || state.running) {
                    "system_service_active"
                } else {
                    "system_service_disabled"
                },
                "support_active": user_unit_property("infinimesh-air-rustdesk.service", "ActiveState")
                    .is_ok_and(|state| matches!(state.as_str(), "active" | "activating")),
                "privacy": "RustDesk ID, temporary password and desktop content are not read by Air"
            });
            print_value(&value, output.json)
        }
        RemoteDesktopCommand::StartSupport => start_remote_support(),
        RemoteDesktopCommand::StopSupport => stop_remote_support(),
    }
}

#[derive(Debug, Serialize)]
struct DesktopSession {
    id: String,
    session_type: String,
    active: bool,
    remote: bool,
}

fn active_desktop_session() -> Result<DesktopSession> {
    let session_id = env::var("XDG_SESSION_ID")
        .ok()
        .filter(|id| !id.is_empty())
        .or_else(|| {
            current_uid().and_then(|uid| {
                command_output(
                    "/usr/bin/loginctl",
                    &[
                        "show-user",
                        &uid.to_string(),
                        "--property=Display",
                        "--value",
                    ],
                )
            })
        })
        .context("no local desktop login session is available")?;
    let property = |name: &str| {
        command_output(
            "/usr/bin/loginctl",
            &[
                "show-session",
                &session_id,
                &format!("--property={name}"),
                "--value",
            ],
        )
        .with_context(|| format!("cannot inspect desktop session property {name}"))
    };
    let active = property("Active")? == "yes";
    let remote = property("Remote")? == "yes";
    let session_type = property("Type")?;
    if !active || remote || !matches!(session_type.as_str(), "wayland" | "x11") {
        bail!("remote support requires an active, local Wayland or X11 desktop session")
    }
    Ok(DesktopSession {
        id: session_id,
        session_type,
        active,
        remote,
    })
}

fn start_remote_support() -> Result<()> {
    let desktop = active_desktop_session()?;
    let rustdesk = command_path("rustdesk")
        .context("the verified RustDesk client is not installed or not on PATH")?;
    set_system_service_state("rustdesk", false, false)
        .context("cannot enforce the active-session-only RustDesk policy")?;

    if user_unit_property("infinimesh-air-rustdesk.service", "ActiveState")
        .is_ok_and(|state| matches!(state.as_str(), "active" | "activating"))
    {
        println!("RustDesk support is already open in the active desktop session");
        return Ok(());
    }

    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")?;
    let config = home.join(".config/rustdesk");
    let data = home.join(".local/share/rustdesk");
    let status = Command::new("/usr/bin/systemd-run")
        .args([
            "--user",
            "--unit=infinimesh-air-rustdesk",
            "--collect",
            "--service-type=exec",
            "--property=NoNewPrivileges=yes",
            "--property=PrivateTmp=yes",
            "--property=ProtectSystem=strict",
            "--property=ProtectHome=read-only",
        ])
        .arg(format!(
            "--property=ReadWritePaths={} {}",
            config.display(),
            data.display()
        ))
        .arg(rustdesk)
        .status()
        .context("cannot start RustDesk in the managed user systemd unit")?;
    if !status.success() {
        bail!("systemd could not start the managed RustDesk support unit: {status}")
    }

    let control_group = user_unit_property("infinimesh-air-rustdesk.service", "ControlGroup")?;
    let active_state = user_unit_property("infinimesh-air-rustdesk.service", "ActiveState")?;
    if control_group.is_empty() || !matches!(active_state.as_str(), "active" | "activating") {
        bail!("RustDesk started without a verifiable managed cgroup; support was not opened")
    }
    println!(
        "RustDesk opened for the active {} session; share its temporary credentials through a separate channel",
        desktop.session_type
    );
    Ok(())
}

fn stop_remote_support() -> Result<()> {
    let status = Command::new("/usr/bin/systemctl")
        .args(["--user", "stop", "infinimesh-air-rustdesk.service"])
        .status()
        .context("cannot stop the managed RustDesk support unit")?;
    if !status.success() {
        bail!("systemd could not stop the managed RustDesk support unit: {status}")
    }
    if user_unit_property("infinimesh-air-rustdesk.service", "ActiveState")
        .is_ok_and(|state| matches!(state.as_str(), "active" | "activating"))
    {
        bail!("RustDesk support unit remained active after the stop request")
    }
    println!("RustDesk support was stopped for the current user session");
    Ok(())
}

fn command_path(command: &str) -> Option<PathBuf> {
    let output = Command::new("/usr/bin/which").arg(command).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
    path.is_absolute().then_some(path)
}

fn command_output(command: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(command).args(arguments).output().ok()?;
    output
        .status
        .success()
        .then(|| {
            String::from_utf8(output.stdout)
                .ok()
                .map(|value| value.trim().to_owned())
        })
        .flatten()
}

fn user_unit_property(unit: &str, property: &str) -> Result<String> {
    command_output(
        "/usr/bin/systemctl",
        &[
            "--user",
            "show",
            unit,
            &format!("--property={property}"),
            "--value",
        ],
    )
    .context("cannot inspect the managed RustDesk user unit")
}

fn launch_desktop_command(command: &str, arguments: &[&str]) -> Result<()> {
    if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("DISPLAY").is_none() {
        bail!("this action requires the active local desktop session")
    }
    Command::new(command)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| {
            format!("cannot open {command}; the verified application is not installed")
        })?;
    Ok(())
}

fn launch_provider_login(provider: ProviderArg) -> Result<()> {
    let (command, arguments) = provider_login_command(provider);
    launch_desktop_command(command, arguments)
}

fn provider_login_command(provider: ProviderArg) -> (&'static str, &'static [&'static str]) {
    match provider {
        ProviderArg::Codex => ("codex", &["login"]),
        ProviderArg::Claude => ("claude", &["auth", "login"]),
    }
}

fn component_views() -> Vec<ComponentView> {
    vec![
        managed_component_view(
            "claude",
            &["claude_desktop", "claude_code"],
            command_version("claude"),
        ),
        managed_component_view(
            "codex",
            &["chatgpt_desktop", "codex_cli"],
            command_version("codex"),
        ),
        managed_component_view("cc_switch", &["cc_switch"], command_version("cc-switch")),
        managed_component_view(
            "happy",
            &["happy_infinimesh"],
            command_version("happy-infinimesh"),
        ),
        managed_component_view(
            "v2raya",
            &["v2raya", "v2ray_core"],
            command_version("v2raya"),
        ),
        local_component_view("openvpn", command_version("openvpn")),
        local_component_view("ibus", command_version_with_args("ibus", &["version"])),
        managed_component_view(
            "rime",
            &["rime_ice"],
            ubuntu_package_version("ibus-rime").map(|version| format!("ibus-rime {version}")),
        ),
        managed_component_view("rustdesk", &["rustdesk"], command_version("rustdesk")),
    ]
}

fn managed_component_view(
    id: &'static str,
    component_ids: &[&str],
    fallback: Option<String>,
) -> ComponentView {
    let states = component_ids
        .iter()
        .map(|component_id| query_managed_component_state(component_id))
        .collect::<Result<Vec<_>>>();
    match states {
        Ok(states) => {
            let (installed, detail) = summarize_managed_states(&states);
            ComponentView {
                id,
                installed,
                detail,
            }
        }
        Err(_) => local_component_view(id, fallback),
    }
}

fn summarize_managed_states(states: &[ComponentState]) -> (bool, String) {
    if let Some(state) = states.iter().find(|state| state.required_but_unavailable()) {
        return (
            false,
            format!(
                "required component {} is unavailable in the active signed compatibility manifest",
                state.component_id
            ),
        );
    }
    let available = states
        .iter()
        .filter(|state| state.available)
        .collect::<Vec<_>>();
    if available.is_empty() {
        return (
            false,
            "not available for this platform in the active signed compatibility manifest".into(),
        );
    }
    let installed = available.iter().all(|state| state.installed);
    if !installed {
        return (
            false,
            "not installed from the active signed compatibility manifest".into(),
        );
    }
    let versions = available
        .iter()
        .flat_map(|state| state.versions.values().filter_map(Clone::clone))
        .collect::<Vec<_>>();
    (
        true,
        if versions.is_empty() {
            "installed from the active signed compatibility manifest".into()
        } else {
            versions.join(" + ")
        },
    )
}

fn local_component_view(id: &'static str, version: Option<String>) -> ComponentView {
    ComponentView {
        id,
        installed: version.is_some(),
        detail: version.unwrap_or_else(|| "not installed or not on PATH".into()),
    }
}

fn system_backend_checks() -> Vec<DoctorCheck> {
    match query_system_health() {
        Ok(health) => vec![
            DoctorCheck {
                code: "service.air_sysd.transport".into(),
                level: if health.dbus_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.dbus_ready {
                    format!("system D-Bus online (air-sysd {})", health.version)
                } else {
                    "air-sysd reported that its D-Bus transport is unavailable".into()
                },
                remediation: (!health.dbus_ready)
                    .then(|| "Start the packaged air-sysd system service.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.owner".into(),
                level: if health.owner_backend_ready && health.registered_owner_uid.is_some() {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: health
                    .registered_owner_uid
                    .map(|uid| format!("local Air owner is registered as UID {uid}"))
                    .unwrap_or_else(|| "no local Air owner is registered".into()),
                remediation: health
                    .registered_owner_uid
                    .is_none()
                    .then(|| "Run airctl init from the local desktop session.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.mutations".into(),
                level: if health.mutation_backend_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.mutation_backend_ready {
                    "structured system mutation backend is ready".into()
                } else {
                    "D-Bus is online, but one or more structured mutation backends remain unavailable"
                        .into()
                },
                remediation: (!health.mutation_backend_ready).then(|| {
                    "Install an Air release with the production mutation backend.".into()
                }),
            },
            DoctorCheck {
                code: "service.air_sysd.ubuntu_packages".into(),
                level: if health.ubuntu_packages_backend_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.ubuntu_packages_backend_ready {
                    "allowlisted Ubuntu package installer is ready".into()
                } else {
                    "Ubuntu package installer is unavailable".into()
                },
                remediation: (!health.ubuntu_packages_backend_ready)
                    .then(|| "Install an Air release with the Ubuntu package backend.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.system_services".into(),
                level: if health.system_services_backend_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.system_services_backend_ready {
                    "allowlisted Air system-service controller is ready".into()
                } else {
                    "Air system-service controller is unavailable".into()
                },
                remediation: (!health.system_services_backend_ready).then(|| {
                    "Install an Air release with the system-service backend.".into()
                }),
            },
            DoctorCheck {
                code: "service.air_sysd.components".into(),
                level: if health.component_backend_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.component_backend_ready {
                    "signed third-party component installer is ready".into()
                } else {
                    "signed third-party component installer has no valid release manifest".into()
                },
                remediation: (!health.component_backend_ready).then(|| {
                    "Install an Air package containing a signed, validated compatibility manifest."
                        .into()
                }),
            },
            DoctorCheck {
                code: "service.air_sysd.manifest".into(),
                level: if health.active_manifest_epoch.is_some() {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: health
                    .active_manifest_epoch
                    .map(|epoch| format!("verified compatibility manifest epoch {epoch}"))
                    .unwrap_or_else(|| "no verified compatibility manifest is active".into()),
                remediation: health.active_manifest_epoch.is_none().then(|| {
                    "Publish and package the validated upstream versions, hashes and release signature."
                        .into()
                }),
            },
            DoctorCheck {
                code: "service.air_sysd.network".into(),
                level: if health.network_backend_ready {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.network_backend_ready {
                    "transactional NetworkManager and kill-switch backend is ready".into()
                } else {
                    "transactional protected-network backend is not connected".into()
                },
                remediation: (!health.network_backend_ready).then(|| {
                    "Install an Air release with the validated NetworkManager transaction backend."
                        .into()
                }),
            },
            DoctorCheck {
                code: "component.ubuntu_packages".into(),
                level: if health.ubuntu_packages_installed {
                    DoctorLevel::Pass
                } else {
                    DoctorLevel::Unavailable
                },
                summary: if health.ubuntu_packages_installed {
                    "all allowlisted Ubuntu packages are installed and independently detected"
                        .into()
                } else {
                    "one or more allowlisted Ubuntu packages are not installed".into()
                },
                remediation: (!health.ubuntu_packages_installed).then(|| {
                    "Open Air in an active local GNOME session and approve the Ubuntu polkit prompt."
                        .into()
                }),
            },
        ],
        Err(error) => vec![
            DoctorCheck {
                code: "service.air_sysd.transport".into(),
                level: DoctorLevel::Unavailable,
                summary: format!("cannot reach air-sysd over the system D-Bus: {error}"),
                remediation: Some("Install and start the packaged air-sysd system service.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.owner".into(),
                level: DoctorLevel::Unavailable,
                summary: "owner state is unavailable because air-sysd is offline".into(),
                remediation: Some("Restore air-sysd, then run airctl init locally.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.mutations".into(),
                level: DoctorLevel::Unavailable,
                summary: "system mutations are unavailable because air-sysd is offline".into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.ubuntu_packages".into(),
                level: DoctorLevel::Unavailable,
                summary: "Ubuntu package installation is unavailable because air-sysd is offline"
                    .into(),
                    remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.system_services".into(),
                level: DoctorLevel::Unavailable,
                summary: "system-service control is unavailable because air-sysd is offline"
                    .into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.components".into(),
                level: DoctorLevel::Unavailable,
                summary: "component installation is unavailable because air-sysd is offline".into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.manifest".into(),
                level: DoctorLevel::Unavailable,
                summary: "compatibility manifest state is unknown because air-sysd is offline".into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "service.air_sysd.network".into(),
                level: DoctorLevel::Unavailable,
                summary: "protected-network mutations are unavailable because air-sysd is offline"
                    .into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
            DoctorCheck {
                code: "component.ubuntu_packages".into(),
                level: DoctorLevel::Unavailable,
                summary: "Ubuntu package state is unknown because air-sysd is offline".into(),
                remediation: Some("Restore the air-sysd D-Bus service first.".into()),
            },
        ],
    }
}

fn system_backend_view() -> SystemBackendView {
    match query_system_health() {
        Ok(health) => SystemBackendView {
            dbus_ready: health.dbus_ready,
            mutation_backend_ready: health.mutation_backend_ready,
            ubuntu_packages_backend_ready: health.ubuntu_packages_backend_ready,
            ubuntu_packages_installed: health.ubuntu_packages_installed,
            system_services_backend_ready: health.system_services_backend_ready,
            component_backend_ready: health.component_backend_ready,
            active_manifest_epoch: health.active_manifest_epoch,
            network_backend_ready: health.network_backend_ready,
            owner_backend_ready: health.owner_backend_ready,
            registered_owner_uid: health.registered_owner_uid,
            detail: format!("air-sysd {}", health.version),
        },
        Err(error) => SystemBackendView {
            dbus_ready: false,
            mutation_backend_ready: false,
            ubuntu_packages_backend_ready: false,
            ubuntu_packages_installed: false,
            system_services_backend_ready: false,
            component_backend_ready: false,
            active_manifest_epoch: None,
            network_backend_ready: false,
            owner_backend_ready: false,
            registered_owner_uid: None,
            detail: error.to_string(),
        },
    }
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
    let json: String = proxy
        .call("GetSystemHealth", &())
        .context("GetSystemHealth D-Bus call failed")?;
    serde_json::from_str(&json).context("air-sysd returned invalid health JSON")
}

fn query_managed_component_state(component_id: &str) -> Result<ComponentState> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call("GetComponentState", &(component_id,))
        .with_context(|| format!("cannot query component {component_id}"))?;
    serde_json::from_str(&json).context("air-sysd returned invalid component state")
}

fn query_system_service_state(service_id: &str) -> Result<ManagedServiceState> {
    let connection =
        zbus::blocking::Connection::system().context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let json: String = proxy
        .call("GetServiceState", &(service_id,))
        .with_context(|| format!("cannot query system service {service_id}"))?;
    serde_json::from_str(&json).context("air-sysd returned invalid service state")
}

fn install_system_component(component_id: &str, manifest_version: u64) -> Result<()> {
    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(std::time::Duration::from_secs(45 * 60))
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let _: () = proxy
        .call("InstallComponent", &(component_id, manifest_version))
        .with_context(|| format!("cannot install component {component_id}"))?;
    Ok(())
}

fn remove_system_component(component_id: &str, preserve_user_data: bool) -> Result<()> {
    let connection = zbus::blocking::connection::Builder::system()
        .context("cannot prepare the system D-Bus connection")?
        .method_timeout(Duration::from_secs(45 * 60))
        .build()
        .context("cannot connect to the system D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AIR_SYSTEM_BUS_NAME,
        AIR_SYSTEM_OBJECT_PATH,
        AIR_SYSTEM_INTERFACE,
    )?;
    let _: () = proxy
        .call("RemoveComponent", &(component_id, preserve_user_data))
        .with_context(|| format!("cannot remove component {component_id}"))?;
    Ok(())
}

fn set_system_service_state(service_id: &str, enabled: bool, running: bool) -> Result<()> {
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

fn command_version(command: &str) -> Option<String> {
    command_version_with_args(command, &["--version"])
}

fn command_version_with_args(command: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(command).args(arguments).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Some(
        if stdout.is_empty() { stderr } else { stdout }
            .lines()
            .next()
            .unwrap_or(command)
            .to_owned(),
    )
}

fn ubuntu_package_version(package: &str) -> Option<String> {
    let output = Command::new("/usr/bin/dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}", package])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_dpkg_installed_version(&String::from_utf8_lossy(&output.stdout))
}

fn parse_dpkg_installed_version(text: &str) -> Option<String> {
    let (status, version) = text.trim().split_once('\t')?;
    (status == "ii ").then(|| version.to_owned())
}

fn decode_public_key(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() == 32 {
        return Ok(bytes.to_vec());
    }
    let text = String::from_utf8_lossy(bytes).trim().to_owned();
    if let Ok(decoded) = hex::decode(&text)
        && decoded.len() == 32
    {
        return Ok(decoded);
    }
    if let Ok(decoded) = BASE64.decode(&text)
        && decoded.len() == 32
    {
        return Ok(decoded);
    }
    bail!("public key must be 32 raw bytes, 64 hex characters, or base64")
}

fn parse_target(value: &str) -> Result<(Option<String>, Option<IpAddr>, u16)> {
    if let Ok(socket) = value.parse::<SocketAddr>() {
        return Ok((None, Some(socket.ip()), socket.port()));
    }
    let (host, port) = value.rsplit_once(':').context("target must be HOST:PORT")?;
    let port = port.parse::<u16>().context("invalid target port")?;
    if let Ok(address) = host.parse::<IpAddr>() {
        Ok((None, Some(address), port))
    } else {
        Ok((Some(normalize_domain(host)?), None, port))
    }
}

fn generated_rule_id(kind: &str, value: &str) -> String {
    let stem: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(32)
        .collect();
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    format!("{kind}-{stem}-{timestamp}")
}

fn bump_policy(policy: &mut NetworkPolicy) {
    policy.version = policy.version.saturating_add(1);
}

fn print_value<T: Serialize + std::fmt::Debug>(value: &T, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{value:#?}");
    }
    Ok(())
}

fn privileged_not_connected(operation: &str) -> Result<()> {
    let backend = system_backend_view();
    if !backend.dbus_ready {
        bail!("{operation} is not available: air-sysd D-Bus is offline")
    }
    if !backend.mutation_backend_ready {
        bail!(
            "{operation} is not available: air-sysd is online but its structured system mutation backend is not ready"
        )
    }
    bail!("{operation} requires an active local session and polkit authorization")
}

impl From<ProtocolArg> for TransportProtocol {
    fn from(value: ProtocolArg) -> Self {
        match value {
            ProtocolArg::Tcp => Self::Tcp,
            ProtocolArg::Udp => Self::Udp,
        }
    }
}

impl From<AppArg> for ManagedApplication {
    fn from(value: AppArg) -> Self {
        match value {
            AppArg::Rustdesk => Self::Rustdesk,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ManagedComponentAction, ProviderArg, create_workspace_below_home,
        ensure_template_capture_platform, managed_component_action, parse_dpkg_installed_version,
        provider_login_command, sensitive_metadata, summarize_managed_states,
        template_managed_component_ids, validate_workspace_name,
    };
    use crate::templates::AirTemplate;
    use air_core::{ComponentState, HostFacts};
    use std::{
        collections::BTreeMap,
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    fn component_state(
        component_id: &str,
        available: bool,
        required: bool,
        installed: bool,
        version: Option<&str>,
    ) -> ComponentState {
        ComponentState {
            schema: 1,
            component_id: component_id.into(),
            available,
            required,
            installed,
            managed_by_air: installed,
            manifest_version: Some(1),
            versions: BTreeMap::from([(component_id.into(), version.map(ToOwned::to_owned))]),
        }
    }

    fn host(os_id: &str, version_id: &str, architecture: &str) -> HostFacts {
        HostFacts {
            os_id: os_id.into(),
            version_id: version_id.into(),
            architecture: architecture.into(),
            desktop: None,
            session_type: None,
            systemd_user_session: false,
            root_available_bytes: 0,
            memory_bytes: 0,
            unix_time: 0,
            secure_boot_enabled: None,
            existing_components: vec![],
        }
    }

    #[test]
    fn package_component_detection_rejects_uninstalled_dpkg_states() {
        assert_eq!(
            parse_dpkg_installed_version("ii \t1.6.0-1"),
            Some("1.6.0-1".into())
        );
        assert_eq!(parse_dpkg_installed_version("un \t"), None);
        assert_eq!(parse_dpkg_installed_version("rc \t1.6.0-1"), None);
    }

    #[test]
    fn provider_metadata_checks_permissions_without_reading_contents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, b"api_key=must-not-be-read").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let metadata = sensitive_metadata("test", path.clone(), false).unwrap();
        assert!(metadata.permission_compliant.unwrap());
        assert_eq!(metadata.size, Some(24));

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let metadata = sensitive_metadata("test", path, false).unwrap();
        assert!(!metadata.permission_compliant.unwrap());
    }

    #[test]
    fn template_components_expand_only_to_closed_managed_ids() {
        let template = AirTemplate::blank(
            "Developer setup".into(),
            None,
            &["claude".into(), "codex".into(), "openvpn".into()],
        )
        .unwrap();
        assert_eq!(
            template_managed_component_ids(&template),
            [
                "chatgpt_desktop",
                "claude_code",
                "claude_desktop",
                "codex_cli"
            ]
        );
    }

    #[test]
    fn optional_unavailable_template_components_are_skipped() {
        let optional = component_state("chatgpt_desktop", false, false, false, None);
        assert_eq!(
            managed_component_action(&optional).unwrap(),
            ManagedComponentAction::SkipUnavailable
        );

        let required = component_state("codex_cli", false, true, false, None);
        assert!(managed_component_action(&required).is_err());
    }

    #[test]
    fn grouped_status_uses_only_available_components() {
        let states = [
            component_state("chatgpt_desktop", false, false, false, None),
            component_state("codex_cli", true, true, true, Some("0.149.1")),
        ];
        assert_eq!(summarize_managed_states(&states), (true, "0.149.1".into()));
    }

    #[test]
    fn template_workspace_creation_refuses_symlink_traversal() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), home.path().join("linked")).unwrap();

        assert!(create_workspace_below_home(home.path(), "linked/project").is_err());
        let created =
            create_workspace_below_home(home.path(), "Infinimesh/Workspaces/demo").unwrap();
        assert!(created.starts_with(fs::canonicalize(home.path()).unwrap()));
        assert!(created.is_dir());
    }

    #[test]
    fn template_capture_rejects_non_target_hosts_before_scanning() {
        let error = ensure_template_capture_platform(&host("macos", "", "aarch64"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("only available on Ubuntu 26.04 LTS x86_64"));
        assert!(error.contains("macos unknown aarch64"));
    }

    #[test]
    fn template_capture_accepts_the_frozen_target_without_a_desktop_session() {
        assert!(ensure_template_capture_platform(&host("ubuntu", "26.04", "x86_64")).is_ok());
    }

    #[test]
    fn workspace_names_cannot_select_an_arbitrary_path() {
        assert_eq!(
            validate_workspace_name("Product Dev").unwrap(),
            "Product Dev"
        );
        assert!(validate_workspace_name("../escape").is_err());
        assert!(validate_workspace_name("nested/path").is_err());
        assert!(validate_workspace_name("\n").is_err());
    }

    #[test]
    fn provider_login_uses_only_official_cli_entrypoints() {
        assert_eq!(
            provider_login_command(ProviderArg::Codex),
            ("codex", &["login"][..])
        );
        assert_eq!(
            provider_login_command(ProviderArg::Claude),
            ("claude", &["auth", "login"][..])
        );
    }
}
