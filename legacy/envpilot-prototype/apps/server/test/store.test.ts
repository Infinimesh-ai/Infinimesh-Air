import { afterEach, describe, expect, it, vi } from "vitest";
import { SqliteStore } from "../src/store.js";

const inventory = {
  platform: "linux" as const,
  architecture: "x64",
  release: "test",
  packageManagers: ["apt" as const],
  executionMode: "apply" as const,
  hostname: "test-device",
  agentVersion: "0.4.0",
};

const network = {
  state: "trusted" as const,
  checkedAt: "2026-08-20T00:00:00.000Z",
  matchedCidr: "10.20.0.0/16",
};

describe("SqliteStore", () => {
  afterEach(() => vi.useRealTimers());

  it("atomically claims a queued job", () => {
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    const job = store.createJob(device.id, store.getTemplate("frontend-starter")!, "tester");

    expect(store.claimNextJob(device.id)?.id).toBe(job.id);
    expect(store.claimNextJob(device.id)).toBeNull();
    expect(store.getJob(job.id)?.status).toBe("running");
    store.close();
  });

  it("authenticates only the original device token", () => {
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    expect(store.authenticate(device.id, "correct-token")).toBe(true);
    expect(store.authenticate(device.id, "wrong-token")).toBe(false);
    store.close();
  });

  it("cancels and retries a job with a new attempt", () => {
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    const original = store.createJob(device.id, store.getTemplate("frontend-starter")!, "tester");
    expect(store.cancelJob(original.id, "tester")?.status).toBe("cancelled");

    const retry = store.retryJob(original.id, "tester");
    expect(retry?.attempt).toBe(2);
    expect(retry?.sourceJobId).toBe(original.id);
    expect(retry?.status).toBe("queued");
    store.close();
  });

  it("marks queued jobs expired instead of leaving them stuck", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-08-20T00:00:00.000Z"));
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    const job = store.createJob(device.id, store.getTemplate("frontend-starter")!, "tester");
    vi.setSystemTime(new Date("2026-08-20T00:11:00.000Z"));

    expect(store.claimNextJob(device.id)).toBeNull();
    expect(store.getJob(job.id)?.status).toBe("expired");
    expect(store.retryJob(job.id, "tester")?.attempt).toBe(2);
    store.close();
  });

  it("records audit events for control actions", () => {
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    store.createJob(device.id, store.getTemplate("frontend-starter")!, "tester");
    expect(store.listAuditEvents().map((event) => event.action)).toEqual([
      "job.created",
      "device.enrolled",
    ]);
    store.close();
  });

  it("creates a template once without silently overwriting it", () => {
    const store = new SqliteStore(":memory:");
    const template = {
      id: "backend-team",
      name: "Backend Team",
      version: 1,
      description: "Backend baseline",
      resources: [{ type: "package" as const, name: "go", manager: "auto" as const }],
    };
    expect(store.createTemplate(template, "tester")?.id).toBe(template.id);
    expect(store.createTemplate({ ...template, version: 2 }, "tester")).toBeNull();
    expect(store.getTemplate(template.id)?.version).toBe(1);
    store.close();
  });

  it("persists the latest server-evaluated network state", () => {
    const store = new SqliteStore(":memory:");
    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    expect(device.network).toEqual(network);

    const untrusted = {
      state: "untrusted" as const,
      checkedAt: "2026-08-20T00:00:10.000Z",
    };
    expect(store.heartbeat(device.id, "correct-token", inventory, untrusted)?.network)
      .toEqual(untrusted);
    store.close();
  });

  it("stores managed credentials atomically and removes them with the template", () => {
    const store = new SqliteStore(":memory:");
    const template = {
      id: "managed-model",
      name: "Managed Model",
      version: 1,
      description: "Encrypted model credential",
      resources: [{
        type: "llm_config" as const,
        provider: "openai" as const,
        model: "gpt-test",
        credentialRef: "secret://credentials/11111111-1111-4111-8111-111111111111",
      }],
    };
    expect(store.createTemplateWithCredentials(template, [{
      ref: "secret://credentials/11111111-1111-4111-8111-111111111111",
      label: "OpenAI API Key",
      kind: "api_key",
      encryptedValue: "encrypted-value",
    }], "tester")?.id).toBe(template.id);
    expect(store.countCredentials(template.id)).toBe(1);
    expect(store.missingCredentialRefs(template)).toEqual([]);

    const device = store.enrollDevice("Test device", inventory, network, "correct-token");
    const job = store.createJob(device.id, template, "tester");
    expect(store.getJobCredentials(job.id, [template.resources[0]!.credentialRef!]))
      .toEqual([expect.objectContaining({
        ref: template.resources[0]!.credentialRef,
        encryptedValue: "encrypted-value",
      })]);
    expect(store.createTemplateWithCredentials(template, [], "tester")).toBeNull();
    expect(store.countCredentials(template.id)).toBe(1);
    expect(store.deleteTemplate(template.id, "tester")).toBe(true);
    expect(store.countCredentials(template.id)).toBe(0);
    store.close();
  });

  it("reports unresolved imported credential references before execution", () => {
    const store = new SqliteStore(":memory:");
    const template = {
      id: "imported-secret",
      name: "Imported Secret",
      version: 1,
      description: "Needs rebinding",
      resources: [{
        type: "environment" as const,
        name: "NPM_TOKEN",
        credentialRef: "secret://credentials/11111111-1111-4111-8111-111111111111",
        scope: "user" as const,
      }],
    };
    store.createTemplate(template, "tester");
    expect(store.missingCredentialRefs(template)).toEqual([
      "secret://credentials/11111111-1111-4111-8111-111111111111",
    ]);
    store.close();
  });

  it("does not reuse old managed credentials when a template is imported over the same ID", () => {
    const store = new SqliteStore(":memory:");
    const credentialRef = "secret://credentials/22222222-2222-4222-8222-222222222222";
    const template = {
      id: "reimported-secret",
      name: "Managed before import",
      version: 1,
      description: "Original",
      resources: [{
        type: "environment" as const,
        name: "NPM_TOKEN",
        credentialRef,
        scope: "user" as const,
      }],
    };
    store.createTemplateWithCredentials(template, [{
      ref: credentialRef,
      label: "NPM token",
      kind: "environment",
      encryptedValue: "encrypted-value",
    }], "tester");
    expect(store.countCredentials(template.id)).toBe(1);

    store.upsertTemplate({ ...template, name: "Imported replacement", version: 2 }, "tester");
    expect(store.countCredentials(template.id)).toBe(0);
    expect(store.missingCredentialRefs(store.getTemplate(template.id)!)).toEqual([credentialRef]);
    store.close();
  });
});
