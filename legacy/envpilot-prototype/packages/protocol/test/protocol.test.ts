import { describe, expect, it } from "vitest";
import {
  deviceInventorySchema,
  deviceSchema,
  networkAttestationSchema,
  stableStringify,
  templateSchema,
} from "../src/index.js";

describe("template protocol", () => {
  it("defaults legacy device inventories to safe plan mode", () => {
    const inventory = deviceInventorySchema.parse({
      platform: "linux",
      architecture: "x64",
      release: "test",
      hostname: "legacy-device",
      agentVersion: "0.3.0",
    });
    expect(inventory.executionMode).toBe("plan");
    expect(inventory.packageManagers).toEqual([]);
  });

  it("allows a one-character display name when the internal ID is valid", () => {
    expect(templateSchema.parse({
      id: "template-1",
      name: "1",
      version: 1,
      resources: [{ type: "package", name: "git", manager: "auto" }],
    }).name).toBe("1");
  });

  it("rejects raw environment values", () => {
    expect(() =>
      templateSchema.parse({
        id: "frontend-team",
        name: "Frontend team",
        version: 1,
        resources: [{
          type: "environment",
          name: "API_KEY",
          credentialRef: "secret://test/api-key",
          scope: "user",
          value: "must-not-be-accepted",
        }],
      }),
    ).toThrow();
  });

  it("serializes object keys deterministically", () => {
    expect(stableStringify({ b: 2, a: { d: 4, c: 3 } })).toBe(
      '{"a":{"c":3,"d":4},"b":2}',
    );
  });

  it("rejects repository parent traversal", () => {
    expect(() => templateSchema.parse({
      id: "unsafe-repository",
      name: "Unsafe repository",
      version: 1,
      resources: [{
        type: "repository",
        url: "https://github.com/company/app.git",
        directory: "../outside",
      }],
    })).toThrow();
  });

  it("rejects raw API keys in model configuration", () => {
    expect(() => templateSchema.parse({
      id: "unsafe-model",
      name: "Unsafe model",
      version: 1,
      resources: [{
        type: "llm_config",
        provider: "openai",
        model: "company-default",
        apiKey: "must-not-be-accepted",
      }],
    })).toThrow();
  });

  it("rejects non-IP values in network attestations", () => {
    expect(() => networkAttestationSchema.parse({ addresses: ["company-wifi"] }))
      .toThrow();
  });

  it("requires the server-evaluated network state on devices", () => {
    expect(() => deviceSchema.parse({
      id: "device_test",
      name: "Test device",
      status: "online",
      registeredAt: "2026-08-20T00:00:00.000Z",
      lastSeenAt: "2026-08-20T00:00:00.000Z",
      inventory: {
        platform: "linux",
        architecture: "x64",
        release: "test",
        hostname: "test-device",
        agentVersion: "0.3.0",
      },
    })).toThrow();
  });
});
