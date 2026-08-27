import type { LlmProvider } from "@envpilot/protocol";
import { lookup } from "node:dns/promises";
import ipaddr from "ipaddr.js";

export interface LlmConnectionInput {
  provider: LlmProvider;
  baseUrl?: string;
  apiKey?: string;
}

export interface LlmDiscoveryResult {
  baseUrl: string;
  latencyMs: number;
  models: string[];
}

interface DiscoveryOptions {
  allowedHosts: string[];
  fetchImpl?: typeof fetch;
}

export class LlmConnectionError extends Error {
  constructor(message: string, readonly statusCode: number) {
    super(message);
  }
}

const defaultBaseUrls: Record<LlmProvider, string> = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com/v1",
  google: "https://generativelanguage.googleapis.com/v1beta",
  "openai-compatible": "",
  ollama: "http://localhost:11434",
  "lm-studio": "http://localhost:1234/v1",
};

export function defaultLlmBaseUrl(provider: LlmProvider): string {
  return defaultBaseUrls[provider];
}

export async function discoverLlmModels(
  input: LlmConnectionInput,
  options: DiscoveryOptions,
): Promise<LlmDiscoveryResult> {
  if (requiresApiKey(input.provider) && !input.apiKey?.trim()) {
    throw new LlmConnectionError("请填写 API Key。", 400);
  }

  const baseUrl = normalizeBaseUrl(input.provider, input.baseUrl);
  const endpoint = modelsEndpoint(input.provider, baseUrl);
  await assertEndpointAllowed(endpoint, input.provider, options.allowedHosts);

  const startedAt = performance.now();
  let response: Response;
  try {
    response = await (options.fetchImpl ?? fetch)(endpoint, {
      method: "GET",
      headers: requestHeaders(input.provider, input.apiKey),
      redirect: "error",
      signal: AbortSignal.timeout(8_000),
    });
  } catch {
    throw new LlmConnectionError("无法连接模型服务，请检查 URL 和网络。", 502);
  }

  if (!response.ok) {
    const message = response.status === 401 || response.status === 403
      ? "API Key 校验失败。"
      : `模型服务返回 HTTP ${response.status}。`;
    throw new LlmConnectionError(message, 502);
  }

  const bodyText = await response.text();
  if (bodyText.length > 2_000_000) {
    throw new LlmConnectionError("模型列表响应过大。", 502);
  }

  let body: unknown;
  try {
    body = JSON.parse(bodyText);
  } catch {
    throw new LlmConnectionError("模型服务未返回有效 JSON。", 502);
  }

  return {
    baseUrl,
    latencyMs: Math.max(1, Math.round(performance.now() - startedAt)),
    models: extractModelIds(input.provider, body).slice(0, 500),
  };
}

function normalizeBaseUrl(provider: LlmProvider, rawBaseUrl: string | undefined): string {
  const value = rawBaseUrl?.trim() || defaultBaseUrls[provider];
  if (!value) throw new LlmConnectionError("请填写接口 URL。", 400);
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    throw new LlmConnectionError("接口 URL 格式不正确。", 400);
  }
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
    throw new LlmConnectionError("接口 URL 只允许不含凭证、查询参数和片段的 HTTP(S) 地址。", 400);
  }
  return url.toString().replace(/\/$/, "");
}

function modelsEndpoint(provider: LlmProvider, baseUrl: string): string {
  return provider === "ollama" ? `${baseUrl}/api/tags` : `${baseUrl}/models`;
}

function requestHeaders(provider: LlmProvider, apiKey: string | undefined): HeadersInit {
  const headers: Record<string, string> = { accept: "application/json" };
  const key = apiKey?.trim();
  if (provider === "anthropic" && key) {
    headers["x-api-key"] = key;
    headers["anthropic-version"] = "2023-06-01";
  } else if (provider === "google" && key) {
    headers["x-goog-api-key"] = key;
  } else if (provider !== "ollama" && key) {
    headers.authorization = `Bearer ${key}`;
  }
  return headers;
}

function extractModelIds(provider: LlmProvider, body: unknown): string[] {
  if (!body || typeof body !== "object") return [];
  const object = body as Record<string, unknown>;
  const rows = Array.isArray(object.models)
    ? object.models
    : Array.isArray(object.data)
      ? object.data
      : [];
  const models = rows.flatMap((row) => {
    if (!row || typeof row !== "object") return [];
    const item = row as Record<string, unknown>;
    const value = provider === "ollama"
      ? item.name ?? item.model
      : item.id ?? item.name;
    if (typeof value !== "string" || !value.trim()) return [];
    return [provider === "google" ? value.replace(/^models\//, "") : value];
  });
  return [...new Set(models)].sort((left, right) => left.localeCompare(right));
}

async function assertEndpointAllowed(
  endpoint: string,
  provider: LlmProvider,
  allowedHosts: string[],
): Promise<void> {
  const { hostname } = new URL(endpoint);
  const normalizedHost = hostname.toLowerCase().replace(/^\[|\]$/g, "");
  const explicitlyAllowed = allowedHosts.some((entry) => hostMatches(normalizedHost, entry));
  const localProviderHost = isLocalProvider(provider)
    && ["localhost", "127.0.0.1", "::1"].includes(normalizedHost);
  if (explicitlyAllowed || localProviderHost) return;

  let addresses: Array<{ address: string }>;
  try {
    addresses = await lookup(hostname, { all: true, verbatim: true });
  } catch {
    throw new LlmConnectionError("无法解析模型服务域名。", 400);
  }
  if (addresses.length === 0 || addresses.some(({ address }) => ipaddr.parse(address).range() !== "unicast")) {
    throw new LlmConnectionError(
      "该接口指向内网或本机地址，管理员需要先加入 ENVPILOT_LLM_ALLOWED_HOSTS。",
      400,
    );
  }
}

function hostMatches(hostname: string, rawEntry: string): boolean {
  const entry = rawEntry.trim().toLowerCase();
  return entry.startsWith("*.")
    ? hostname.endsWith(entry.slice(1)) && hostname !== entry.slice(2)
    : hostname === entry;
}

function requiresApiKey(provider: LlmProvider): boolean {
  return !isLocalProvider(provider);
}

function isLocalProvider(provider: LlmProvider): boolean {
  return provider === "ollama" || provider === "lm-studio";
}
