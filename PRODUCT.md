# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

The current web surface is a development preview of the planned GTK4/libadwaita
desktop application. The production node platform is Ubuntu 26.04 LTS Desktop,
x86_64, GNOME, Wayland, and a single managed user.

## Users

- A developer receiving a new Infinimesh Air workstation who needs a repeatable,
  inspectable setup.
- An operator pairing and monitoring Air nodes through JingSi without receiving
  unrestricted host access.
- A local administrator who explicitly approves privileged installation and
  network changes through polkit.

## Product Purpose

Infinimesh Air turns an official Ubuntu installation into a managed AI development
node. It installs and checks a pinned software stack, exposes Claude Code and Codex
CLI sessions through Happy and JingSi, manages protected network modes, initializes
the local input method, and provides diagnostics, repair, update, and uninstall
workflows.

Success means installation is idempotent, every privileged change is narrow and
recoverable, remote sessions never gain more authority than the local user, and no
Provider credentials or private workspace content reach Infinimesh Cloud.
The first launch starts configuration automatically; there is no separate
"execute configuration" action and no user-visible sequence of terminal commands.

## Positioning

Air is a controlled Ubuntu node lifecycle and remote Agent access layer. It does
not replace Ubuntu, Claude, Codex, CC Switch, Happy, OpenVPN, v2rayA, Rime, or
RustDesk; it composes verified upstream components behind explicit local approval,
signed compatibility manifests, and fail-closed network transactions.

## Operating Context

- The first release is installed on stock Ubuntu 26.04 LTS Desktop x86_64.
- `air-deviced` owns device identity and opaque Cloud relay as a dedicated non-root
  system user.
- `air-agentd` and `airctl` run as the current user and manage Workspaces, sessions,
  approvals, health, and semantic policy.
- `air-sysd` is the only root component and accepts only structured, allowlisted
  D-Bus operations guarded by polkit.
- Air may apply user-entered, non-secret Codex and Claude Code defaults to their
  official local configurations. Provider credentials remain local: pending API
  keys live only in GNOME Keyring and are handed only to the official clients.
  Account OAuth remains interactive and is launched in the active local desktop.
- Happy/JingSi handles Agent sessions; RustDesk handles user-authorized desktop
  maintenance. Neither transport wraps or replaces the other.

## Capabilities and Constraints

- P0 target: preflight, installation state machine, four Air components, signed
  compatibility manifests, Workspace management, pairing/presence contracts,
  Happy adapters, OpenVPN-over-v2rayA and transparent proxy modes, fail-closed DNS
  and IPv6 policy, direct route whitelist, IBus/Rime Ice, RustDesk client, status,
  diagnostics, portable user-owned templates, update, repair, and uninstall.
- P1 target: GTK4 setup UI, multiple Workspaces, stable/beta channels, node
  revocation, key rotation, manifest rollback, self-hosted RustDesk OSS, and a
  20-50 device closed beta.
- No custom ISO, local model deployment, ARM64, multi-user support, macOS, Windows,
  arbitrary root shell, implicit proxy fallback, or Cloud upload of Provider,
  VPN, proxy, RustDesk, Rime, or Workspace secrets.
- Remote actors cannot obtain polkit approval. Network mutations and permission
  expansions require an active local session.
- Third-party artifacts come only from verified official sources and a signed,
  rollback-protected compatibility manifest. Formal installation never uses
  `curl | bash`.

## Brand Commitments

- Product name: **Infinimesh Air**.
- Repository/directory identifier requested by the team: `infinimeshair`.
- Local component names remain `air-deviced`, `air-agentd`, `airctl`, `air-sysd`,
  and `air-desktop` as frozen by the technical plan.
- Product copy must distinguish local approval, Cloud-visible metadata, and data
  that never leaves the device.

## Evidence on Hand

- Technical implementation plan dated 2026-08-24, supplied by the team.
- Existing EnvPilot TypeScript prototype demonstrating signed jobs, device
  heartbeat, persistent history, and a responsive operations console.
- No production compatibility manifest, upstream binary hashes, field-test data,
  or Ubuntu 26.04 hardware validation results are available yet. Future work must
  not fabricate them.

## Product Principles

1. Local authority stays local.
2. Every system change is structured, idempotent, inspectable, and recoverable.
3. Network protection fails closed and never silently downgrades.
4. Air integrates upstream tools without taking over their credentials or private
   data.
5. Status claims must come from independent checks, not from a completed command
   alone.
6. Templates belong to every user; sharing them never implies an organization,
   administrator, or centrally enforced policy.

## Accessibility & Inclusion

The desktop experience must work with GNOME keyboard navigation, visible focus,
screen readers, system text scaling, reduced motion, and Chinese/English content.
Status cannot rely on color alone.
