import { describe, expect, it } from "vitest";
import { isInputRepairResult, isInputStatus } from "../src/input";

describe("input method API payloads", () => {
  it("accepts metadata-only Rime status", () => {
    expect(isInputStatus({
      ibus: "IBus 1.5",
      rime_deployer: null,
      managed_patch_verified: true,
      managed_patch_detail: "verified",
      managed_base_files: 120,
      preserved_local_base_files: 2,
      note: "Air does not read Rime user dictionaries",
    })).toBe(true);
  });

  it("rejects malformed counts and repair results", () => {
    expect(isInputStatus({
      ibus: null,
      rime_deployer: null,
      managed_patch_verified: false,
      managed_patch_detail: "missing",
      managed_base_files: "120",
      preserved_local_base_files: 0,
      note: "local",
    })).toBe(false);
    expect(isInputRepairResult({
      schema: 1,
      preserved_local_files: [],
      replaced_local_files: [false],
      patch_verified: true,
    })).toBe(false);
  });
});
