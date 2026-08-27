import { describeResource, type DeviceInventory, type Resource } from "@envpilot/protocol";
import { randomUUID } from "node:crypto";
import { access, chmod, mkdir, readFile, rename, stat, writeFile } from "node:fs/promises";
import os from "node:os";
import { delimiter, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { runCommand, type CommandRunner } from "./command.js";

export interface ExecutionResult {
  level: "info" | "success";
  message: string;
}

export interface ExecutorOptions {
  mode: "plan" | "apply";
  platform?: DeviceInventory["platform"];
  homeDirectory?: string;
  environment?: NodeJS.ProcessEnv;
  credentials?: ReadonlyMap<string, string>;
  runner?: CommandRunner;
  commandExists?: (name: string) => Promise<boolean>;
  signal?: AbortSignal;
  projectRoot?: string;
  allowedRoots?: string[];
  isRoot?: boolean;
}

interface ExecutionContext {
  mode: ExecutorOptions["mode"];
  platform: DeviceInventory["platform"];
  homeDirectory: string;
  environment: NodeJS.ProcessEnv;
  credentials: ReadonlyMap<string, string>;
  runner: CommandRunner;
  commandExists(name: string): Promise<boolean>;
  signal?: AbortSignal;
  projectRoot?: string;
  allowedRoots: string[];
  isRoot: boolean;
}

type PackageManager = "brew" | "winget" | "apt" | "dnf";

const packageExecutables: Record<string, string> = {
  node: "node",
  git: "git",
  docker: "docker",
  python: "python3",
  go: "go",
  java: "java",
};

export async function executeResource(
  resource: Resource,
  options: ExecutorOptions,
): Promise<ExecutionResult> {
  const context = createContext(options);
  if (context.mode === "plan") {
    return { level: "info", message: `[plan] ${describeResource(resource)}.` };
  }

  switch (resource.type) {
    case "package":
      return installPackage(resource, context);
    case "git_identity":
      return configureGitIdentity(resource, context);
    case "ssh_key":
      return ensureSshKey(resource, context);
    case "editor_extension":
      return installEditorExtension(resource, context);
    case "environment":
      return configureEnvironment(resource, context);
    case "repository":
      return checkoutRepository(resource, context);
    case "llm_config":
      return configureLlm(resource, context);
  }
}

function createContext(options: ExecutorOptions): ExecutionContext {
  const platform = options.platform ?? currentPlatform();
  const environment = options.environment ?? process.env;
  const homeDirectory = resolve(options.homeDirectory ?? os.homedir());
  const commandExists = options.commandExists
    ?? ((name: string) => isExecutableAvailable(name, environment, platform));
  return {
    mode: options.mode,
    platform,
    homeDirectory,
    environment,
    credentials: options.credentials ?? new Map(),
    runner: options.runner ?? runCommand,
    commandExists,
    signal: options.signal,
    projectRoot: options.projectRoot,
    allowedRoots: [homeDirectory, ...(options.allowedRoots ?? [])].map((root) => resolve(root)),
    isRoot: options.isRoot ?? (typeof process.getuid === "function" && process.getuid() === 0),
  };
}

async function installPackage(
  resource: Extract<Resource, { type: "package" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  const executable = executableFor(resource.name, context.platform);
  if (executable && await context.commandExists(executable)) {
    if (!resource.version || await installedVersionMatches(executable, resource.version, context)) {
      return { level: "success", message: `${resource.name} already satisfies the requested configuration.` };
    }
  }

  const manager = await selectPackageManager(resource.manager, context);
  const packageName = approvedPackageName(resource.name, resource.version, manager);
  if (!packageName) {
    throw new Error(`${resource.name} is not in EnvPilot's approved ${manager} package catalog.`);
  }
  const command = packageInstallCommand(manager, packageName, context);
  await context.runner({
    ...command,
    environment: context.environment,
    signal: context.signal,
    timeoutMs: 15 * 60_000,
  });

  if (executable && await context.commandExists(executable)
    && resource.version && !(await installedVersionMatches(executable, resource.version, context))) {
    throw new Error(`${resource.name} was installed but does not report the requested version ${resource.version}.`);
  }
  return {
    level: "success",
    message: `${resource.name}${resource.version ? ` ${resource.version}` : ""} installed with ${manager}.`,
  };
}

async function configureGitIdentity(
  resource: Extract<Resource, { type: "git_identity" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  await requireCommand("git", context);
  await context.runner({
    command: "git",
    args: ["config", "--global", "user.name", resource.name],
    environment: context.environment,
    signal: context.signal,
  });
  await context.runner({
    command: "git",
    args: ["config", "--global", "user.email", resource.email],
    environment: context.environment,
    signal: context.signal,
  });
  return { level: "success", message: `Git identity configured for ${resource.email}.` };
}

async function ensureSshKey(
  resource: Extract<Resource, { type: "ssh_key" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  await requireCommand("ssh-keygen", context);
  const sshDirectory = join(context.homeDirectory, ".ssh");
  const keyPath = join(sshDirectory, `id_ed25519_${resource.provider}`);
  const publicKeyPath = `${keyPath}.pub`;
  await mkdir(sshDirectory, { recursive: true, mode: 0o700 });
  await safeChmod(sshDirectory, 0o700);

  const privateExists = await pathExists(keyPath);
  const publicExists = await pathExists(publicKeyPath);
  if (!privateExists) {
    await context.runner({
      command: "ssh-keygen",
      args: ["-q", "-t", "ed25519", "-C", resource.account, "-f", keyPath, "-N", ""],
      environment: context.environment,
      signal: context.signal,
    });
  } else if (!publicExists) {
    const result = await context.runner({
      command: "ssh-keygen",
      args: ["-y", "-f", keyPath],
      environment: context.environment,
      signal: context.signal,
    });
    await writeAtomic(publicKeyPath, `${result.stdout.trim()}\n`, 0o644);
  }
  await safeChmod(keyPath, 0o600);
  await safeChmod(publicKeyPath, 0o644);

  const host = resource.provider === "github"
    ? "github.com"
    : resource.provider === "gitlab" ? "gitlab.com" : undefined;
  if (host) {
    const configPath = join(sshDirectory, "config");
    const identityPath = keyPath.replaceAll("\\", "/");
    await upsertManagedBlock(configPath, `ssh-${resource.provider}`, [
      `Host ${host}`,
      `  IdentityFile ${identityPath}`,
      "  IdentitiesOnly yes",
    ], 0o600);
  }
  return {
    level: "success",
    message: privateExists
      ? `${resource.provider} SSH key is already configured locally.`
      : `${resource.provider} SSH key generated locally; its public key is ready for provider registration.`,
  };
}

async function installEditorExtension(
  resource: Extract<Resource, { type: "editor_extension" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  await requireCommand("code", context);
  await context.runner({
    command: "code",
    args: ["--install-extension", resource.extension, "--force"],
    environment: context.environment,
    signal: context.signal,
    timeoutMs: 5 * 60_000,
  });
  return { level: "success", message: `VS Code extension ${resource.extension} installed.` };
}

async function configureEnvironment(
  resource: Extract<Resource, { type: "environment" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  const value = requireCredential(resource.credentialRef, context);
  await persistEnvironmentVariable(resource.name, value, resource.scope, context);
  return { level: "success", message: `${resource.name} configured in ${resource.scope} scope.` };
}

async function checkoutRepository(
  resource: Extract<Resource, { type: "repository" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  await requireCommand("git", context);
  const target = resolveTemplatePath(resource.directory, context.homeDirectory);
  assertAllowedPath(target, context.allowedRoots, false);
  if (!(await pathExists(target))) {
    await mkdir(dirname(target), { recursive: true });
    const args = ["clone"];
    if (resource.branch) args.push("--branch", resource.branch, "--single-branch");
    args.push("--", resource.url, target);
    await context.runner({
      command: "git",
      args,
      environment: context.environment,
      signal: context.signal,
      timeoutMs: 15 * 60_000,
    });
    return { level: "success", message: `Repository cloned into ${resource.directory}.` };
  }

  const repositoryCheck = await context.runner({
    command: "git",
    args: ["-C", target, "rev-parse", "--is-inside-work-tree"],
    environment: context.environment,
    signal: context.signal,
  });
  if (repositoryCheck.stdout.trim() !== "true") {
    throw new Error(`${resource.directory} exists but is not a Git working tree.`);
  }
  const remote = await context.runner({
    command: "git",
    args: ["-C", target, "remote", "get-url", "origin"],
    environment: context.environment,
    signal: context.signal,
  });
  if (normalizeRepositoryUrl(remote.stdout) !== normalizeRepositoryUrl(resource.url)) {
    throw new Error(`${resource.directory} already points at another Git remote.`);
  }
  if (resource.branch) {
    const branch = await context.runner({
      command: "git",
      args: ["-C", target, "branch", "--show-current"],
      environment: context.environment,
      signal: context.signal,
    });
    if (branch.stdout.trim() !== resource.branch) {
      throw new Error(`${resource.directory} exists on branch ${branch.stdout.trim() || "detached HEAD"}; EnvPilot will not switch an existing working tree automatically.`);
    }
  }
  return { level: "success", message: `Repository ${resource.directory} is already configured.` };
}

async function configureLlm(
  resource: Extract<Resource, { type: "llm_config" }>,
  context: ExecutionContext,
): Promise<ExecutionResult> {
  const variables: Record<string, string> = {
    ENVPILOT_LLM_PROVIDER: resource.provider,
    ENVPILOT_LLM_MODEL: resource.model,
  };
  if (resource.baseUrl) variables.ENVPILOT_LLM_BASE_URL = resource.baseUrl;
  const credential = resource.credentialRef
    ? requireCredential(resource.credentialRef, context)
    : undefined;

  if (resource.provider === "openai" || resource.provider === "openai-compatible" || resource.provider === "lm-studio") {
    if (credential) variables.OPENAI_API_KEY = credential;
    if (resource.baseUrl) variables.OPENAI_BASE_URL = resource.baseUrl;
    variables.OPENAI_MODEL = resource.model;
  } else if (resource.provider === "anthropic") {
    if (credential) variables.ANTHROPIC_API_KEY = credential;
    if (resource.baseUrl) variables.ANTHROPIC_BASE_URL = resource.baseUrl;
    variables.ANTHROPIC_MODEL = resource.model;
  } else if (resource.provider === "google") {
    if (credential) {
      variables.GOOGLE_API_KEY = credential;
      variables.GEMINI_API_KEY = credential;
    }
    variables.GEMINI_MODEL = resource.model;
  } else if (resource.provider === "ollama" && resource.baseUrl) {
    variables.OLLAMA_HOST = resource.baseUrl;
  }

  for (const [name, value] of Object.entries(variables)) {
    await persistEnvironmentVariable(name, value, "user", context);
  }
  const configDirectory = envPilotConfigDirectory(context);
  await mkdir(configDirectory, { recursive: true, mode: 0o700 });
  await writeAtomic(join(configDirectory, "llm.json"), `${JSON.stringify({
    provider: resource.provider,
    model: resource.model,
    ...(resource.baseUrl ? { baseUrl: resource.baseUrl } : {}),
  }, null, 2)}\n`, 0o600);
  return { level: "success", message: `${resource.provider} model ${resource.model} configured.` };
}

async function persistEnvironmentVariable(
  name: string,
  value: string,
  scope: "user" | "project",
  context: ExecutionContext,
): Promise<void> {
  if (scope === "project") {
    const projectRootValue = context.projectRoot ?? context.environment.ENVPILOT_PROJECT_ROOT;
    if (!projectRootValue) {
      throw new Error(`Project-scoped variable ${name} requires ENVPILOT_PROJECT_ROOT on the Agent.`);
    }
    const projectRoot = resolve(projectRootValue);
    assertAllowedPath(projectRoot, [...context.allowedRoots, projectRoot], true);
    const stateDirectory = join(projectRoot, ".envpilot");
    const statePath = join(stateDirectory, "environment.json");
    const state = await readStringRecord(statePath);
    state[name] = value;
    await mkdir(stateDirectory, { recursive: true, mode: 0o700 });
    await writeAtomic(statePath, `${JSON.stringify(state, null, 2)}\n`, 0o600);
    const dotenv = Object.entries(state)
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([key, child]) => `${key}=${JSON.stringify(child)}`)
      .join("\n");
    await writeAtomic(join(projectRoot, ".env.envpilot"), `${dotenv}\n`, 0o600);
    return;
  }

  if (context.platform === "win32") {
    const powershell = await firstAvailableCommand(["pwsh", "powershell.exe", "powershell"], context);
    if (!powershell) throw new Error("PowerShell is required to configure Windows user environment variables.");
    await context.runner({
      command: powershell,
      args: [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "$ErrorActionPreference='Stop';[Environment]::SetEnvironmentVariable($env:ENVPILOT_ENV_NAME,$env:ENVPILOT_ENV_VALUE,'User')",
      ],
      environment: {
        ...context.environment,
        ENVPILOT_ENV_NAME: name,
        ENVPILOT_ENV_VALUE: value,
      },
      signal: context.signal,
      redact: [value],
    });
    return;
  }

  const configDirectory = envPilotConfigDirectory(context);
  const statePath = join(configDirectory, "environment.json");
  const state = await readStringRecord(statePath);
  state[name] = value;
  await mkdir(configDirectory, { recursive: true, mode: 0o700 });
  await writeAtomic(statePath, `${JSON.stringify(state, null, 2)}\n`, 0o600);
  const shellEnvironment = [
    "# Managed by EnvPilot. Do not commit this file.",
    ...Object.entries(state)
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([key, child]) => `export ${key}=${quoteShellValue(child)}`),
    "",
  ].join("\n");
  await writeAtomic(join(configDirectory, "environment"), shellEnvironment, 0o600);

  const sourceLine = "[ -f \"$HOME/.config/envpilot/environment\" ] && . \"$HOME/.config/envpilot/environment\"";
  await upsertManagedBlock(join(context.homeDirectory, ".profile"), "environment", [sourceLine], 0o644);
  if (context.platform === "darwin" || await pathExists(join(context.homeDirectory, ".zshrc"))) {
    await upsertManagedBlock(join(context.homeDirectory, ".zshrc"), "environment", [sourceLine], 0o644);
  }
}

async function installedVersionMatches(
  executable: string,
  expected: string,
  context: ExecutionContext,
): Promise<boolean> {
  try {
    const result = await context.runner({
      command: executable,
      args: ["--version"],
      environment: context.environment,
      signal: context.signal,
      timeoutMs: 30_000,
    });
    const actual = `${result.stdout}\n${result.stderr}`.match(/\d+(?:\.\d+)*/)?.[0];
    if (!actual) return false;
    const expectedParts = expected.match(/\d+(?:\.\d+)*/)?.[0]?.split(".");
    const actualParts = actual.split(".");
    return Boolean(expectedParts?.every((part, index) => actualParts[index] === part));
  } catch {
    return false;
  }
}

async function selectPackageManager(
  requested: Extract<Resource, { type: "package" }>["manager"],
  context: ExecutionContext,
): Promise<PackageManager> {
  const supported = context.platform === "win32"
    ? ["winget"] as const
    : context.platform === "darwin" ? ["brew"] as const : ["apt", "dnf"] as const;
  if (requested !== "auto") {
    if (!(supported as readonly string[]).includes(requested)) {
      throw new Error(`${requested} cannot be used on ${context.platform}.`);
    }
    await requireCommand(requested, context);
    return requested;
  }
  const selected = await firstAvailableCommand([...supported], context) as PackageManager | undefined;
  if (!selected) throw new Error(`No supported package manager is available on ${context.platform}.`);
  return selected;
}

function approvedPackageName(name: string, version: string | undefined, manager: PackageManager): string | null {
  const generic: Record<string, Record<PackageManager, string | null>> = {
    git: { brew: "git", winget: "Git.Git", apt: "git", dnf: "git" },
    node: { brew: versionedFormula("node", version), winget: "OpenJS.NodeJS.LTS", apt: "nodejs", dnf: "nodejs" },
    python: { brew: versionedFormula("python", version), winget: versionedWingetPython(version), apt: "python3", dnf: "python3" },
    docker: { brew: "docker", winget: "Docker.DockerDesktop", apt: "docker.io", dnf: "moby-engine" },
    go: { brew: "go", winget: "GoLang.Go", apt: "golang-go", dnf: "golang" },
    java: { brew: "openjdk", winget: "EclipseAdoptium.Temurin.21.JDK", apt: "default-jdk", dnf: "java-latest-openjdk-devel" },
  };
  return generic[name]?.[manager] ?? null;
}

function packageInstallCommand(
  manager: PackageManager,
  packageName: string,
  context: ExecutionContext,
): { command: string; args: string[] } {
  if (manager === "brew") return { command: "brew", args: ["install", packageName] };
  if (manager === "winget") {
    return {
      command: "winget",
      args: ["install", "--id", packageName, "--exact", "--silent", "--disable-interactivity", "--accept-package-agreements", "--accept-source-agreements"],
    };
  }
  const args = manager === "apt"
    ? ["apt-get", "install", "-y", "--no-install-recommends", packageName]
    : ["dnf", "install", "-y", packageName];
  if (context.isRoot) return { command: args[0]!, args: args.slice(1) };
  return { command: "sudo", args: ["-n", ...args] };
}

function versionedFormula(name: string, version?: string): string {
  const prefix = version?.match(/^\d+(?:\.\d+)?/)?.[0];
  return prefix ? `${name}@${prefix}` : name;
}

function versionedWingetPython(version?: string): string {
  const prefix = version?.match(/^\d+\.\d+/)?.[0];
  return prefix ? `Python.Python.${prefix}` : "Python.Python.3.13";
}

function executableFor(name: string, platform: DeviceInventory["platform"]): string | undefined {
  if (name === "python" && platform === "win32") return "python";
  return packageExecutables[name];
}

async function requireCommand(name: string, context: ExecutionContext): Promise<void> {
  if (!(await context.commandExists(name))) throw new Error(`${name} is required but is not available on PATH.`);
}

async function firstAvailableCommand(names: string[], context: ExecutionContext): Promise<string | undefined> {
  for (const name of names) {
    if (await context.commandExists(name)) return name;
  }
  return undefined;
}

function requireCredential(ref: string, context: ExecutionContext): string {
  const value = context.credentials.get(ref);
  if (!value) throw new Error("A required managed credential was not delivered for this job.");
  return value;
}

function envPilotConfigDirectory(context: ExecutionContext): string {
  if (context.platform === "win32") {
    return resolve(context.environment.APPDATA ?? join(context.homeDirectory, "AppData", "Roaming"), "EnvPilot");
  }
  return join(context.homeDirectory, ".config", "envpilot");
}

function resolveTemplatePath(value: string, homeDirectory: string): string {
  if (value === "~") return homeDirectory;
  if (value.startsWith("~/") || value.startsWith("~\\")) return resolve(homeDirectory, value.slice(2));
  return isAbsolute(value) ? resolve(value) : resolve(homeDirectory, value);
}

function assertAllowedPath(target: string, roots: string[], allowRoot: boolean): void {
  const allowed = roots.some((root) => {
    const relation = relative(root, target);
    return (allowRoot && relation === "") || (relation !== "" && relation !== ".." && !relation.startsWith(`..${sep}`) && !isAbsolute(relation));
  });
  if (!allowed) throw new Error(`Target path is outside the Agent's approved roots: ${target}`);
}

async function readStringRecord(path: string): Promise<Record<string, string>> {
  try {
    const value = JSON.parse(await readFile(path, "utf8")) as unknown;
    if (!value || typeof value !== "object" || Array.isArray(value)) {
      throw new Error(`EnvPilot state at ${path} is not a string map.`);
    }
    return Object.fromEntries(Object.entries(value).filter((entry): entry is [string, string] => typeof entry[1] === "string"));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return {};
    throw error;
  }
}

async function upsertManagedBlock(path: string, id: string, lines: string[], mode: number): Promise<void> {
  const start = `# >>> EnvPilot ${id} >>>`;
  const end = `# <<< EnvPilot ${id} <<<`;
  let current = "";
  try {
    current = await readFile(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const startIndex = current.indexOf(start);
  const endIndex = current.indexOf(end, startIndex + start.length);
  if ((startIndex === -1) !== (endIndex === -1)) {
    throw new Error(`Refusing to edit malformed EnvPilot block in ${path}.`);
  }
  if (startIndex !== -1 && endIndex !== -1) {
    current = `${current.slice(0, startIndex)}${current.slice(endIndex + end.length)}`.trimEnd();
  } else {
    current = current.trimEnd();
  }
  const block = [start, ...lines, end].join("\n");
  await writeAtomic(path, `${current ? `${current}\n\n` : ""}${block}\n`, mode);
}

async function writeAtomic(path: string, value: string, mode: number): Promise<void> {
  await mkdir(dirname(path), { recursive: true });
  const temporaryPath = `${path}.envpilot-${randomUUID()}.tmp`;
  await writeFile(temporaryPath, value, { mode });
  await rename(temporaryPath, path);
  await safeChmod(path, mode);
}

async function safeChmod(path: string, mode: number): Promise<void> {
  try { await chmod(path, mode); } catch { /* Windows ACLs are managed by the user profile. */ }
}

async function pathExists(path: string): Promise<boolean> {
  try { await stat(path); return true; } catch { return false; }
}

function quoteShellValue(value: string): string {
  return `'${value.replaceAll("'", `'\\''`)}'`;
}

function normalizeRepositoryUrl(value: string): string {
  return value.trim().replace(/\/+$/, "").replace(/\.git$/, "").toLowerCase();
}

function currentPlatform(): DeviceInventory["platform"] {
  const platform = os.platform();
  if (platform !== "darwin" && platform !== "win32" && platform !== "linux") {
    throw new Error(`Unsupported platform: ${platform}`);
  }
  return platform;
}

async function isExecutableAvailable(
  name: string,
  environment: NodeJS.ProcessEnv,
  platform: DeviceInventory["platform"],
): Promise<boolean> {
  const pathValue = environment.PATH;
  if (!pathValue) return false;
  const suffixes = platform === "win32"
    ? (environment.PATHEXT ?? ".EXE;.CMD;.BAT;.COM").split(";").map((suffix) => suffix.toLowerCase()).concat("")
    : [""];
  for (const directory of pathValue.split(delimiter).filter(Boolean)) {
    for (const suffix of suffixes) {
      try {
        await access(join(directory, `${name}${suffix}`));
        return true;
      } catch {
        // Keep searching without invoking a shell.
      }
    }
  }
  return false;
}
