# Infinimesh Air

Infinimesh Air turns an official Ubuntu 26.04 LTS Desktop x86_64 installation into
a controlled AI development node. It composes verified upstream applications with
local Workspace policy, JingSi/Happy Agent access, protected networking, Chinese
input, remote support, and recoverable lifecycle operations.

This repository is the implementation foundation for the technical plan dated
2026-08-24. It is not a custom Ubuntu distribution and it does not upload Provider
credentials, VPN/proxy configuration, Rime user data, or Workspace content.

## User flow

The target product does not ask a new user to install compilers, clone this
repository, or run component commands. A release is delivered as a signed Air
APT package. On the first launch Air immediately starts the detected configuration
plan and opens one native polkit prompt when privileged work becomes necessary.
After that approval, Air checks, applies, independently verifies, persists,
resumes, and rolls back the complete configuration transaction without per-step
buttons or terminal instructions.

Provider login, VPN/proxy material, Workspace selection, and remote desktop
consent still require explicit local input because Air must not invent, upload,
or silently broaden those credentials and permissions. Air pauses at the relevant
screen, collects the minimum input, and then continues the same transaction. These
are not package-installation or terminal steps.

Every local user can create, capture, import, export, and share Air templates.
Quick capture records detected component versions, portable Workspace paths,
semantic network policy, and optional Git identity. Ordinary templates have no
field capable of carrying API keys, tokens, private keys, VPN material, proxy
subscriptions, or Workspace contents.

## Architecture

| Component | Privilege | Responsibility |
| --- | --- | --- |
| `air-deviced` | dedicated non-root system user | identity, presence, pairing, opaque relay |
| `air-agentd` | current user | Workspaces, Happy lifecycle, approvals, safe status |
| `airctl` | current user | install, doctor, pairing, network policy, repair, uninstall |
| `air-sysd` | root via polkit | narrow APT, systemd, NetworkManager and nftables operations |

Happy/JingSi Agent sessions and RustDesk desktop support are independent control
planes. Remote Agents cannot receive root or polkit authorization.

## Development

```bash
cargo test --workspace
cargo run -p airctl -- doctor --json
npm install
npm run dev:web
```

An unsigned Ubuntu development package can be assembled on the target platform:

```bash
cargo build --workspace --release --locked
packaging/debian/build-package.sh --binary-dir target/release --output-dir dist
packaging/debian/verify-package.sh dist/infinimesh-air_0.1.0_amd64.deb
```

A release build supplies the offline-signed compatibility envelope and its public
key to `build-package.sh` using `--compatibility-manifest` and
`--compatibility-public-key`. Without both files Air deliberately completes only
the Ubuntu foundation and reports third-party setup as paused.

This package exercises the installation boundary. It does not replace the
required signed Infinimesh APT repository for production distribution.

On a packaged node, the enabled `air-agentd` user service begins the implemented
configuration plan automatically after the supported GNOME session starts. The
developer commands above inspect or preview the repository; they are not the
intended new-device installation flow.

The web application is a development UX preview of the planned GTK4/libadwaita
`air-desktop`. Its loopback-only development API exposes Doctor, automatic-install
state, templates, Workspace authorization, Codex and Claude Code
auto-configuration, guided official account login, Provider probes,
input repair, safe OpenVPN
import and active-session RustDesk controls through `airctl`. Production system
operations belong to `air-sysd`
and structured D-Bus contracts, not to a browser or arbitrary shell endpoint.

## Repository map

```text
crates/                 Rust Air components and shared libraries
desktop/                production desktop application boundary
packaging/              systemd, polkit, Debian and APT assets
manifests/              signed compatibility manifest inputs/examples
integration-tests/      host and contract tests
apps/web/               development desktop UX preview
docs/                   architecture, migration and delivery status
```

Read [implementation status](docs/implementation-status.md) before treating a plan
item as shipped. The technical design deliberately requires Ubuntu 26.04 VM and
real-device validation for NetworkManager, GNOME/Wayland, IBus, RustDesk and the
OpenVPN-over-v2rayA chain.
