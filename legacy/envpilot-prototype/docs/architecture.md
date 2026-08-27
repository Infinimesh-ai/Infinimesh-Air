# EnvPilot architecture

## Product boundary

EnvPilot separates intent, orchestration, and privileged execution.

```text
Web console -> Control server <- outbound connection/polling <- Local agent -> Config engine
                    |                                         |
              templates/jobs                           platform adapters
              audit/inventory                        privilege helper (later)
```

The browser never invokes a shell command. It asks the control server to create a structured job for a specific enrolled device. The local agent initiates network traffic, verifies the job, and dispatches allowlisted resource types to the config engine.

Happy-style remote AI sessions can be added as an optional diagnostic module. They are not the deterministic configuration engine and never bypass resource validation or privilege policy.

## User journey

1. IT preinstalls the agent with MDM, a system image, cloud-init, or a one-time installer.
2. The agent enrolls, creates its device identity, and reports inventory.
3. The employee signs in to the internal console. Team and role determine the default templates.
4. The employee or operator previews a template and starts a job.
5. The server binds and signs that job with its persistent Ed25519 identity.
6. The agent receives the job over its outbound channel, verifies it, and creates a local execution plan.
7. The Agent resolves only the credentials bound to that running job, executes allowlisted platform adapters, and reports structured progress and verification results.

## Configuration layers

Templates are merged in this order, while company policy remains non-overridable:

```text
company baseline -> department/role -> project -> personal non-secret preferences
```

Templates contain package versions, repository locations, editor settings, network profile identifiers, and opaque secret references. The web builder sends newly entered API keys and environment secrets to the control server over the credential-creation endpoint; the server encrypts them before committing the template and credentials in one transaction. Raw API keys, passwords, private keys, browser cookies, and long-lived cloud credentials are prohibited from templates, exports, and signed jobs.

## Delivery milestones

### 1. Runnable control loop

- [x] Shared template/job protocol
- [x] Device enrollment and inventory
- [x] Visual template creation, import, export, deletion, and plan preview
- [x] Ed25519-signed job dispatch
- [x] Dry-run allowlisted agent
- [x] Live web status

### 2. Trusted execution

- [x] SQLite database and append-only application audit log
- [ ] Organization SSO and RBAC
- [ ] Per-device certificates and key rotation
- [x] Atomic claim, leases, cancellation, retries, recovery, and verification events
- [x] Encrypted credential storage and managed secret references
- [ ] Organization policy engine
- [x] Running-job-scoped device secret-reference resolution

### 3. Platform execution

- [x] Deterministic Homebrew, winget, apt, and dnf package adapters
- [x] Cross-platform Git, SSH, repository, editor, environment, and LLM adapters
- [ ] macOS app, LaunchDaemon, and privileged helper
- [ ] Windows desktop app, Windows Service, and UAC-aware helper
- [ ] Linux systemd service and privilege-separated helper
- MDM, Intune, Jamf, cloud-init, and golden-image installers

### 4. Integrations and assisted recovery

- GitHub OAuth/device flow and SSH public-key registration
- Vault/KMS, cloud role, registry, VPN, and certificate integrations
- Optional Codex/Claude/local-model diagnostics
- AI-generated remediation proposals that must compile to validated resources
