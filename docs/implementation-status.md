# Implementation status

This repository is being migrated from the EnvPilot prototype to Infinimesh Air.
The technical plan describes a 13-week P0/P1 program; this file distinguishes code
that exists from planned work so the UI and documentation do not report false
completion.

## Foundation implemented here

- Product and security boundary frozen in `PRODUCT.md`.
- Rust workspace and crate boundaries matching the Air repository layout.
- Ubuntu 26.04 x86_64/GNOME/systemd/disk/memory/session preflight model.
- Idempotent installation state model with check/apply/verify/rollback contracts.
- Automatic installation coordinator that advances the complete ordered plan,
  skips verified work, persists every transition, resumes interrupted steps, and
  rolls back a step after independent verification failure.
- First-launch UX contract: opening Air begins preflight automatically, system
  authorization is requested only when needed, and there is no per-step install
  button or terminal-based user workflow.
- Structured component/service identifiers for the privileged helper.
- Production system D-Bus name, object and read-only `GetSystemHealth` transport;
  Doctor reports transport and mutation readiness as separate checks.
- Read-only `GetComponentState` for the Ubuntu package plan, including independently
  observed versions, Air journal ownership, and the applied plan version.
- A real allowlisted Ubuntu package backend for OpenVPN/NetworkManager integration,
  IBus/Rime prerequisites, Git, CA certificates, GNOME Keyring, and jq. It runs as
  a one-shot systemd worker, records root-only before/after state, verifies every
  package, serializes APT transactions, and only rolls back packages Air added
  that have not drifted since installation.
- `air-agentd` begins the implemented package portion automatically after a valid
  local GNOME login. It first performs preflight and component-state checks, then
  requests the native polkit authorization and independently verifies completion;
  denied or failed attempts are rate-limited instead of creating a prompt loop.
- Allowlisted system-service state inspection and mutation for `air-deviced`.
  The backend accepts no unit names, serializes changes, snapshots enabled/running
  state, applies a deterministic systemctl plan, independently verifies it, and
  restores the original state after a partial failure. User services and
  `air-sysd` itself are deliberately outside this root method.
- Local device identity bootstrap in `air-deviced`. On first start it creates an
  Ed25519 key pair under the dedicated service account with `0700` directories,
  a `0600` raw private key, and a `0644` raw public key. It reuses the identity
  across restarts and refuses to overwrite malformed or mismatched key material.
- Single-owner registration persisted beside the device identity. Every privileged
  mutation resolves the D-Bus caller UID, requires it to match the registered
  non-root desktop owner, and still requires polkit. `air-agentd` registers itself
  automatically and `airctl init` provides an explicit recovery path.
- A bounded local `air-deviced` Unix socket authenticated with kernel peer
  credentials. It reloads owner state for each request and returns only device and
  pairing metadata; private keys, Workspace content and session payloads are never
  exposed through this socket.
- Compatibility manifest parsing, source allowlisting, SHA-256 verification,
  Ed25519/JCS signature verification, and release epoch rollback protection.
- A signed-manifest third-party component backend for the fixed Claude, Codex,
  CC Switch, Happy, v2rayA/Core, Rime Ice and RustDesk identifiers. It follows
  only component-specific official-source allowlists, constrains redirects,
  limits artifact/archive sizes, verifies SHA-256 before mutation, validates
  Debian package identity/version, supports raw or single-member tar executables,
  records root-only transactions, refuses non-recoverable replacement, and
  independently verifies the installed result. Failed installs restore the
  previous Air-managed package or activation symlink.
- Offline `air-manifest sign` tooling and package-builder inputs for a signed
  compatibility envelope and raw Ed25519 public key. Development packages may
  omit these files and then report the component backend as unavailable; a
  release package must include both.
- `air-agentd` now advances from the Ubuntu foundation through every enabled
  signed component, enforces stopped/disabled defaults for v2rayA and the RustDesk
  system service, starts the Happy user service, records a user-readable
  automatic-install phase, and pauses honestly when the release manifest or
  required local input is unavailable.
- Rime Ice deployment that copies only verified system base data into the local
  IBus Rime directory. It hashes the managed inventory, preserves and records
  locally changed base files by default, never reads user dictionaries, keeps the
  latest three private backups, structurally merges the three managed Patch values,
  adds the GNOME input source, deploys and independently verifies the result.
  Explicit local repair may replace conflicting base files only after the user
  chooses that option.
- Provider UX and CLI integration that saves validated Codex and Claude Code
  configuration intent, structurally merges managed defaults into
  `~/.codex/config.toml` and `~/.claude/settings.json`, and keeps API keys only in
  GNOME Keyring. Codex API-key login uses the official command over stdin; Claude
  Code reads its key through a bounded local helper. Account OAuth remains
  interactive: Air launches the official Codex or Claude Code flow from the active
  desktop and polls only the clients' login status. Keys and model responses are
  never echoed.
- Repair and uninstall orchestration. Repair rechecks and reinstalls missing
  signed components; uninstall reverses Air-managed component journals, restores
  the Ubuntu package snapshot, optionally removes exact user-owned Air/CC Switch
  data directories, and schedules package self-removal while preserving device
  identity and Workspace contents by default.
- Semantic direct-whitelist validation and explain output; no raw nftables or shell
  input is accepted.
- Safe OpenVPN import from bounded D-Bus bytes. The backend rejects active hooks,
  plugins, external key paths and TAP profiles; constrains the resulting
  NetworkManager connection to the Air owner; disables autoconnect; independently
  verifies the connection and removes it after a partial failure.
- Root-owned protected-network transaction parsing, read-only runtime state and a
  closed rollback executor for NetworkManager UUIDs, the fixed Air nftables table
  and v2rayA service. The 120-second systemd worker invokes `air-sysd` directly,
  validates root-owned journals and is idempotent; it no longer runs `airctl` as
  root. Chain activation does not create these journals until the authenticated
  v2rayA adapter is available.
- Diagnostic redaction policy and machine-readable Doctor bundles containing
  metadata, bounded redacted Air journals and service state, while excluding
  Provider/VPN/RustDesk/Rime dictionary/Workspace content.
- `airctl` command surface for status, Doctor, manifest verification, Workspace
  creation/authorization/revocation, guided Provider login,
  template plan/apply, OpenVPN import and rollback, input repair, and active-session
  remote desktop start/stop.
- Strict user-owned Air templates with blank creation, privacy-filtered local
  capture, import, export, listing, and deletion. Templates reject unknown fields,
  unsupported components, absolute Workspace paths, oversized files, duplicate
  entries, and any attempt to add an API-key field. The development UI connects
  these operations through a loopback-only API with same-origin mutation checks.
- Template plan and apply operations that resolve component versions exclusively
  through the active signed manifest, independently verify installed components,
  skip optional components unavailable on the target platform, fail closed for
  unavailable required components,
  safely create Workspace paths below the canonical home directory, apply Git
  metadata and semantic network policy, and write a private application report.
- The development GUI now exposes Codex and Claude Code configuration, guided
  official account login with local status polling, real template plan/apply,
  metadata-only Provider tests, Workspace creation/existing-directory authorization/
  revocation, safe OpenVPN upload/import, input-method
  repair choices and active-session-only RustDesk start/stop. Unsupported host and
  unavailable system-service states are shown as blockers rather than success.
- Reproducible Ubuntu 26.04 amd64 development `.deb` assembly and verification.
  The package installs all four Air binaries, D-Bus and polkit policy, creates
  the dedicated non-login system account, starts system services, and globally
  enables `air-agentd` only for graphical sessions. It also starts the Agent when
  a supported local desktop is already active and stops active user Agents before
  package removal. Remove preserves device and user data for the explicit Air
  purge workflow.
- A repeatable Ubuntu package lifecycle test covering same-version reinstall,
  remove-time service shutdown, preservation of device identity and transaction
  journals, and service recovery after reinstall.

## Deliberately not claimed as complete

- Signed Air APT repository/bootstrap and complete protected-network activation.
  Package, third-party component, repair/uninstall, allowlisted service operations,
  OpenVPN import and the rollback executor are implemented; overall mutation
  readiness remains false until activation is connected and validated.
- Authenticated v2rayA node selection, OpenVPN-over-v2rayA and transparent-proxy
  activation, encrypted bootstrap DNS, DNS/IPv6 leak prevention, kill-switch rule
  installation, transaction confirmation and real-host rollback validation.
- A signed, Ubuntu-validated third-party compatibility release. The unsigned
  candidate pins official ChatGPT/Codex desktop 26.820.60940, Codex CLI 0.149.1,
  and Claude Code 2.1.246 artifacts and hashes; it still requires Ubuntu 26.04
  reference-image validation and offline Ed25519 signing. The example manifest
  and all other third-party components remain placeholders and cannot be shipped.
- Infinimesh Cloud services, device registration/revocation, ISCP integration,
  JingSi module, Happy fork, or RustDesk OSS deployment.
- GTK4/libadwaita production desktop application.
- Upstream application real-device compatibility validation. The installation
  engine and pinned candidate exist, but no release may ship that candidate before
  all three applications are tested on Ubuntu 26.04 and the manifest is signed.
- Signed Air APT bootstrap package and the remaining operations that connect the
  complete transaction to NetworkManager, nftables, Cloud device registration,
  ISCP relay, JingSi pairing and an actual Happy fork artifact.

## Ubuntu 26.04 validation evidence

The Ubuntu package worker has been exercised on an Ubuntu 26.04 LTS x86_64 GNOME
test node. It installed the missing packages from the configured Ubuntu archives,
persisted a `0700` root-owned journal directory and `0600` before/after journal,
verified all nine target package versions, and completed a second identical run
without invoking APT. An SSH D-Bus caller was denied by polkit before a journal or
package mutation could be created. This validates this backend only; it is not
evidence that the remaining P0 components are complete.

The `air-deviced` service backend was validated against the packaged systemd unit:
its read-only state matched independent `systemctl` results, Doctor reported the
backend separately, and an SSH mutation was denied by polkit without changing the
service.

The packaged `air-deviced` also created a 32-byte Ed25519 private key and matching
32-byte public key with the expected ownership and permissions. The public key
remained unchanged across a service restart. A deliberately mismatched key pair
was rejected in an isolated test directory without either file being replaced.
This validates only the local identity bootstrap; Cloud registration, rotation,
revocation, and pairing remain unimplemented.

The development Debian package was also built twice with a fixed source epoch
and produced the same SHA-256. It passed package layout, ELF architecture,
maintainer-script permission, systemd unit, installation, dedicated-account,
D-Bus health, and service activation checks on the same target. This is an
unsigned development artifact, not the production APT trust chain.

The same package then passed the automated maintenance lifecycle test on that
node. A same-version reinstall left the device public key and root-owned package
journal unchanged. Package removal disabled the global user unit and stopped both
system services while preserving those data. Reinstall restored the enabled and
active services, D-Bus health, and the original identity with its expected file
permissions. The reusable check is
`integration-tests/ubuntu-package-lifecycle.sh`.

These items require upstream artifacts, Cloud contracts, Ubuntu 26.04 VMs, and
real hardware/network testing. A development preview may visualize their states,
but it must label simulated or unavailable data.
