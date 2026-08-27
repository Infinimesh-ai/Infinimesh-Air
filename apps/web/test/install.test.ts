import { describe, expect, it } from "vitest";
import { isAutomaticInstallStatus } from "../src/install";

describe("automatic install status", () => {
  it("accepts a bounded agent status payload", () => {
    expect(isAutomaticInstallStatus({
      schema: 1,
      updated_at: 1_787_638_400,
      status: "paused",
      phase: "v2raya",
      detail: "verification failed",
    })).toBe(true);
  });

  it("rejects unknown states and malformed details", () => {
    expect(isAutomaticInstallStatus({
      schema: 1,
      status: "pretend_complete",
      phase: "complete",
      detail: "ok",
    })).toBe(false);
    expect(isAutomaticInstallStatus({
      schema: 1,
      status: "applying",
      phase: "codex_cli",
      detail: { secret: true },
    })).toBe(false);
  });
});
