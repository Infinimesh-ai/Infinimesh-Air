import { stableStringify } from "@envpilot/protocol";
import { verify } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { loadSigningIdentity } from "../src/signing.js";

describe("server signing identity", () => {
  it("persists one Ed25519 identity across restarts", async () => {
    const directory = await mkdtemp(join(tmpdir(), "envpilot-signing-"));
    try {
      const first = await loadSigningIdentity(directory);
      const second = await loadSigningIdentity(directory);
      const payload = { job: "test", version: 1 };
      const signature = first.signPayload(payload);

      expect(second.publicKey).toBe(first.publicKey);
      expect(verify(
        null,
        Buffer.from(stableStringify(payload)),
        second.publicKey,
        Buffer.from(signature, "base64"),
      )).toBe(true);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
