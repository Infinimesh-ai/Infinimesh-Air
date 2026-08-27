import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { loadCredentialVault } from "../src/credentials.js";

describe("credential vault", () => {
  it("persists its key and encrypts values with authenticated encryption", async () => {
    const directory = await mkdtemp(join(tmpdir(), "envpilot-credentials-"));
    try {
      const first = await loadCredentialVault(directory);
      const encrypted = first.encrypt("sk-test-super-secret");
      expect(encrypted).not.toContain("sk-test-super-secret");
      expect(first.decrypt(encrypted)).toBe("sk-test-super-secret");

      const second = await loadCredentialVault(directory);
      expect(second.decrypt(encrypted)).toBe("sk-test-super-secret");
      expect(second.encrypt("sk-test-super-secret")).not.toBe(encrypted);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
