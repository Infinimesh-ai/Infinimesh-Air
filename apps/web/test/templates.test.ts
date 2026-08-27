import { afterEach, describe, expect, it, vi } from "vitest";
import { applyTemplate, captureTemplate, fetchTemplates, planTemplate } from "../src/templates";

const summary = {
  id: "developer-setup-123",
  name: "Developer setup",
  description: "Portable environment",
  revision: 1,
  created_at: "2026-08-24T00:00:00Z",
  updated_at: "2026-08-24T00:00:00Z",
  origin: "captured",
  component_count: 2,
  workspace_count: 1,
  includes_git_identity: false,
} as const;

const template = {
  schema: 1,
  id: summary.id,
  name: summary.name,
  description: summary.description,
  revision: 1,
  created_at: summary.created_at,
  updated_at: summary.updated_at,
  target: "ubuntu-26.04-amd64",
  origin: "captured",
  components: [{ id: "codex", version: "1.0.0" }],
  git: null,
  workspaces: [{ relative_path: "Projects/demo" }],
  network_policy: null,
  required_inputs: [],
} as const;

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("template API", () => {
  it("accepts a validated template list", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(JSON.stringify([summary]), {
      status: 200,
      headers: { "content-type": "application/json" },
    })));
    await expect(fetchTemplates()).resolves.toEqual([summary]);
  });

  it("rejects malformed list data", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(JSON.stringify([{ name: "missing id" }]), {
      status: 200,
      headers: { "content-type": "application/json" },
    })));
    await expect(fetchTemplates()).rejects.toThrow("无法识别的模板列表");
  });

  it("sends capture privacy choices explicitly", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify(template), {
      status: 200,
      headers: { "content-type": "application/json" },
    }));
    vi.stubGlobal("fetch", fetchMock);

    await captureTemplate({
      name: "Developer setup",
      description: "Portable environment",
      include_git_identity: false,
      include_workspaces: true,
      include_network_policy: true,
    });

    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toMatchObject({
      include_git_identity: false,
      include_workspaces: true,
      include_network_policy: true,
    });
  });

  it("surfaces the local API recovery message", async () => {
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("offline")));
    await expect(fetchTemplates()).rejects.toThrow("无法连接本机 Air 服务");
  });

  it("accepts a blocked plan without applying it", async () => {
    const blockedPlan = {
      schema: 1,
      template_id: template.id,
      template_name: template.name,
      target: "ubuntu-26.04-amd64",
      platform_ready: false,
      actions: [{
        kind: "component",
        target: "codex",
        requires_system_authorization: true,
      }],
      missing_required_inputs: ["Provider 登录"],
      version_resolution: "signed manifest only",
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(JSON.stringify(blockedPlan), {
      status: 200,
      headers: { "content-type": "application/json" },
    })));
    await expect(planTemplate(template.id)).resolves.toEqual(blockedPlan);
  });

  it("rejects an apply response that only claims success", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(JSON.stringify({
      schema: 1,
      template_id: template.id,
      complete: true,
    }), {
      status: 200,
      headers: { "content-type": "application/json" },
    })));
    await expect(applyTemplate(template.id)).rejects.toThrow("无法识别的模板应用结果");
  });
});
