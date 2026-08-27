export type ProviderId = "claude" | "codex";

export type CodexAuthMethod = "chatgpt" | "api_key";
export type CodexPermissions = "read_only" | "workspace_write";
export type ProviderConfigurationState =
  | "not_configured"
  | "pending_install"
  | "pending_apply"
  | "applied"
  | "awaiting_login"
  | "error";
export type CodexConfigurationState = ProviderConfigurationState;

export type CodexConfigurationStatus = {
  schema: 1;
  status: CodexConfigurationState;
  auth_method: CodexAuthMethod | null;
  model: string | null;
  base_url: string | null;
  permissions: CodexPermissions | null;
  codex_installed: boolean;
  login_detected: boolean;
  api_key_staged: boolean;
  detail: string;
  updated_at: number | null;
};

export type ConfigureCodexInput = {
  auth_method: CodexAuthMethod;
  api_key?: string;
  model?: string;
  base_url?: string;
  permissions: CodexPermissions;
};

export type ClaudeAuthMethod = "claude_account" | "api_key";
export type ClaudePermissions = "read_only" | "workspace_write";

export type ClaudeConfigurationStatus = {
  schema: 1;
  status: ProviderConfigurationState;
  auth_method: ClaudeAuthMethod | null;
  model: string | null;
  base_url: string | null;
  permissions: ClaudePermissions | null;
  claude_installed: boolean;
  login_detected: boolean;
  api_key_stored: boolean;
  detail: string;
  updated_at: number | null;
};

export type ConfigureClaudeInput = {
  auth_method: ClaudeAuthMethod;
  api_key?: string;
  model?: string;
  base_url?: string;
  permissions: ClaudePermissions;
};

export type ProviderTestResult = {
  provider: ProviderId;
  reachable: boolean;
  detail: string;
};

export async function openCcSwitch(): Promise<void> {
  await mutate("/api/air/provider/open", {});
}

export async function startProviderLogin(provider: ProviderId): Promise<void> {
  await mutate("/api/air/provider/login", { provider });
}

export async function fetchCodexConfiguration(): Promise<CodexConfigurationStatus> {
  const response = await fetch("/api/air/provider/codex", { cache: "no-store" });
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(errorDetail(payload, "无法读取 Codex 配置状态。"));
  }
  if (!isCodexConfigurationStatus(payload)) {
    throw new Error("Codex 配置状态格式无法识别。");
  }
  return payload;
}

export async function fetchClaudeConfiguration(): Promise<ClaudeConfigurationStatus> {
  const response = await fetch("/api/air/provider/claude", { cache: "no-store" });
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(errorDetail(payload, "无法读取 Claude Code 配置状态。"));
  }
  if (!isClaudeConfigurationStatus(payload)) {
    throw new Error("Claude Code 配置状态格式无法识别。");
  }
  return payload;
}

export async function configureCodex(input: ConfigureCodexInput): Promise<CodexConfigurationStatus> {
  const payload = await mutate("/api/air/provider/codex", input);
  if (!isCodexConfigurationStatus(payload)) {
    throw new Error("Codex 配置结果格式无法识别。");
  }
  return payload;
}

export async function configureClaude(input: ConfigureClaudeInput): Promise<ClaudeConfigurationStatus> {
  const payload = await mutate("/api/air/provider/claude", input);
  if (!isClaudeConfigurationStatus(payload)) {
    throw new Error("Claude Code 配置结果格式无法识别。");
  }
  return payload;
}

export async function testProvider(provider: ProviderId): Promise<ProviderTestResult> {
  const payload = await mutate("/api/air/provider/test", { provider });
  if (!isRecord(payload)
    || payload.provider !== provider
    || payload.reachable !== true
    || typeof payload.detail !== "string") {
    throw new Error("Provider 测试返回了无法识别的结果。");
  }
  return payload as ProviderTestResult;
}

async function mutate(path: string, body: object): Promise<unknown> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(errorDetail(payload, "本机 Provider 操作失败。"));
  }
  return payload;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function isCodexConfigurationStatus(value: unknown): value is CodexConfigurationStatus {
  if (!isRecord(value)) return false;
  const states: CodexConfigurationState[] = [
    "not_configured", "pending_install", "pending_apply", "applied", "awaiting_login", "error",
  ];
  const methods: CodexAuthMethod[] = ["chatgpt", "api_key"];
  const permissions: CodexPermissions[] = ["read_only", "workspace_write"];
  return value.schema === 1
    && typeof value.status === "string"
    && states.includes(value.status as CodexConfigurationState)
    && (value.auth_method === null
      || (typeof value.auth_method === "string" && methods.includes(value.auth_method as CodexAuthMethod)))
    && (value.model === null || typeof value.model === "string")
    && (value.base_url === null || typeof value.base_url === "string")
    && (value.permissions === null
      || (typeof value.permissions === "string" && permissions.includes(value.permissions as CodexPermissions)))
    && typeof value.codex_installed === "boolean"
    && typeof value.login_detected === "boolean"
    && typeof value.api_key_staged === "boolean"
    && typeof value.detail === "string"
    && (value.updated_at === null || (typeof value.updated_at === "number" && value.updated_at >= 0));
}

export function isClaudeConfigurationStatus(value: unknown): value is ClaudeConfigurationStatus {
  if (!isRecord(value)) return false;
  const methods: ClaudeAuthMethod[] = ["claude_account", "api_key"];
  const permissions: ClaudePermissions[] = ["read_only", "workspace_write"];
  return hasConfigurationLifecycle(value)
    && (value.auth_method === null
      || (typeof value.auth_method === "string" && methods.includes(value.auth_method as ClaudeAuthMethod)))
    && (value.model === null || typeof value.model === "string")
    && (value.base_url === null || typeof value.base_url === "string")
    && (value.permissions === null
      || (typeof value.permissions === "string" && permissions.includes(value.permissions as ClaudePermissions)))
    && typeof value.claude_installed === "boolean"
    && typeof value.login_detected === "boolean"
    && typeof value.api_key_stored === "boolean";
}

function hasConfigurationLifecycle(value: Record<string, unknown>) {
  const states: ProviderConfigurationState[] = [
    "not_configured", "pending_install", "pending_apply", "applied", "awaiting_login", "error",
  ];
  return value.schema === 1
    && typeof value.status === "string"
    && states.includes(value.status as ProviderConfigurationState)
    && typeof value.detail === "string"
    && (value.updated_at === null || (typeof value.updated_at === "number" && value.updated_at >= 0));
}

function errorDetail(value: unknown, fallback: string) {
  return isRecord(value) && typeof value.error === "string" ? value.error : fallback;
}
