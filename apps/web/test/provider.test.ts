import { afterEach, describe, expect, it, vi } from "vitest";
import {
  configureClaude,
  configureCodex,
  fetchClaudeConfiguration,
  fetchCodexConfiguration,
  isClaudeConfigurationStatus,
  isCodexConfigurationStatus,
  startProviderLogin,
} from "../src/provider";

const status = {
  schema: 1,
  status: "pending_install",
  auth_method: "api_key",
  model: "codex-model",
  base_url: "https://api.example.com/v1",
  permissions: "workspace_write",
  codex_installed: false,
  login_detected: false,
  api_key_staged: true,
  detail: "waiting for Codex",
  updated_at: 1_787_616_000,
} as const;

const claudeStatus = {
  schema: 1,
  status: "applied",
  auth_method: "api_key",
  model: "claude-sonnet",
  base_url: "https://gateway.example.com/anthropic",
  permissions: "workspace_write",
  claude_installed: true,
  login_detected: true,
  api_key_stored: true,
  detail: "configured",
  updated_at: 1_787_616_000,
} as const;

afterEach(() => vi.unstubAllGlobals());

describe("Codex configuration API", () => {
  it("accepts the versioned configuration lifecycle without a credential value", () => {
    expect(isCodexConfigurationStatus(status)).toBe(true);
    expect(isCodexConfigurationStatus({ ...status, status: "done" })).toBe(false);
    expect(JSON.stringify(status)).not.toContain("sk-");
  });

  it("loads configuration state from the local-only endpoint", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(JSON.stringify(status), {
      status: 200,
      headers: { "content-type": "application/json" },
    })));
    await expect(fetchCodexConfiguration()).resolves.toEqual(status);
  });

  it("sends the API key only in the local request body", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({
      ...status,
      status: "applied",
      codex_installed: true,
      login_detected: true,
      api_key_staged: false,
    }), { status: 200, headers: { "content-type": "application/json" } }));
    vi.stubGlobal("fetch", fetchMock);

    await configureCodex({
      auth_method: "api_key",
      api_key: "sk-local-only-example",
      model: "codex-model",
      permissions: "workspace_write",
    });

    expect(fetchMock.mock.calls[0][0]).toBe("/api/air/provider/codex");
    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toMatchObject({
      auth_method: "api_key",
      api_key: "sk-local-only-example",
      permissions: "workspace_write",
    });
  });

  it("starts only the selected official account login flow", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ ok: true }), {
      status: 200,
      headers: { "content-type": "application/json" },
    }));
    vi.stubGlobal("fetch", fetchMock);

    await startProviderLogin("codex");

    expect(fetchMock.mock.calls[0][0]).toBe("/api/air/provider/login");
    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toEqual({ provider: "codex" });
  });
});

describe("Claude Code configuration API", () => {
  it("accepts lifecycle metadata without exposing a credential", () => {
    expect(isClaudeConfigurationStatus(claudeStatus)).toBe(true);
    expect(isClaudeConfigurationStatus({ ...claudeStatus, auth_method: "oauth_token" })).toBe(false);
    expect(JSON.stringify(claudeStatus)).not.toContain("sk-ant-");
  });

  it("loads Claude status from its local-only endpoint", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify(claudeStatus), {
      status: 200,
      headers: { "content-type": "application/json" },
    }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(fetchClaudeConfiguration()).resolves.toEqual(claudeStatus);
    expect(fetchMock.mock.calls[0][0]).toBe("/api/air/provider/claude");
  });

  it("sends the API key only in the local request body", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify(claudeStatus), {
      status: 200,
      headers: { "content-type": "application/json" },
    }));
    vi.stubGlobal("fetch", fetchMock);

    await configureClaude({
      auth_method: "api_key",
      api_key: "sk-ant-local-only-example",
      model: "claude-sonnet",
      permissions: "workspace_write",
    });

    expect(fetchMock.mock.calls[0][0]).toBe("/api/air/provider/claude");
    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toMatchObject({
      auth_method: "api_key",
      api_key: "sk-ant-local-only-example",
      permissions: "workspace_write",
    });
  });
});
