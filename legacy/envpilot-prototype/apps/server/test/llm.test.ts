import { describe, expect, it, vi } from "vitest";
import { discoverLlmModels } from "../src/llm.js";

describe("LLM model discovery", () => {
  it("uses bearer authentication and returns sorted OpenAI-compatible models", async () => {
    const fetchImpl = vi.fn(async (_input: string | URL | Request, init?: RequestInit) => {
      expect(new Headers(init?.headers).get("authorization")).toBe("Bearer test-key");
      return new Response(JSON.stringify({ data: [{ id: "model-b" }, { id: "model-a" }] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }) as unknown as typeof fetch;

    const result = await discoverLlmModels({
      provider: "openai-compatible",
      baseUrl: "https://models.example.test/v1",
      apiKey: "test-key",
    }, { allowedHosts: ["models.example.test"], fetchImpl });

    expect(result.models).toEqual(["model-a", "model-b"]);
    expect(fetchImpl).toHaveBeenCalledWith(
      "https://models.example.test/v1/models",
      expect.objectContaining({ method: "GET", redirect: "error" }),
    );
  });

  it("uses Google API-key headers and normalizes model names", async () => {
    const fetchImpl = vi.fn(async (_input: string | URL | Request, init?: RequestInit) => {
      expect(new Headers(init?.headers).get("x-goog-api-key")).toBe("google-key");
      return new Response(JSON.stringify({ models: [{ name: "models/gemini-2.5-pro" }] }));
    }) as unknown as typeof fetch;

    const result = await discoverLlmModels({
      provider: "google",
      apiKey: "google-key",
    }, { allowedHosts: ["generativelanguage.googleapis.com"], fetchImpl });
    expect(result.models).toEqual(["gemini-2.5-pro"]);
  });

  it("rejects link-local metadata endpoints before making a request", async () => {
    const fetchImpl = vi.fn() as unknown as typeof fetch;
    await expect(discoverLlmModels({
      provider: "openai-compatible",
      baseUrl: "http://169.254.169.254/latest",
      apiKey: "test-key",
    }, { allowedHosts: [], fetchImpl })).rejects.toThrow("管理员需要先加入");
    expect(fetchImpl).not.toHaveBeenCalled();
  });

  it("does not expose an upstream response body when authentication fails", async () => {
    const fetchImpl = vi.fn(async () => new Response("secret diagnostic body", { status: 401 })) as unknown as typeof fetch;
    await expect(discoverLlmModels({
      provider: "openai",
      apiKey: "wrong-key",
    }, { allowedHosts: ["api.openai.com"], fetchImpl })).rejects.toThrow("API Key 校验失败");
  });
});
