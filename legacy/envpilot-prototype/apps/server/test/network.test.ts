import { describe, expect, it } from "vitest";
import { createNetworkPolicy, evaluateDeviceNetwork } from "../src/network.js";

const checkedAt = "2026-08-20T00:00:00.000Z";

describe("corporate network evaluation", () => {
  it("is unconfigured until an administrator supplies a CIDR", () => {
    const policy = createNetworkPolicy(undefined, false);
    expect(evaluateDeviceNetwork(
      { addresses: ["192.168.20.71"] },
      "127.0.0.1",
      policy,
      checkedAt,
    )).toEqual({ state: "unconfigured", checkedAt });
  });

  it("trusts an agent address only when it matches an explicit company CIDR", () => {
    const policy = createNetworkPolicy("10.20.0.0/16, 192.168.20.0/24", false);
    expect(evaluateDeviceNetwork(
      { addresses: ["192.168.20.71"] },
      "127.0.0.1",
      policy,
      checkedAt,
    )).toEqual({
      state: "trusted",
      checkedAt,
      matchedCidr: "192.168.20.0/24",
    });
  });

  it("rejects addresses outside the configured company CIDRs", () => {
    const policy = createNetworkPolicy("10.20.0.0/16", false);
    expect(evaluateDeviceNetwork(
      { addresses: ["192.168.20.71"] },
      "203.0.113.4",
      policy,
      checkedAt,
    )).toEqual({ state: "untrusted", checkedAt });
  });

  it("requires a successful probe when the policy enables it", () => {
    const policy = createNetworkPolicy("192.168.20.0/24", true);
    expect(evaluateDeviceNetwork(
      { addresses: ["192.168.20.71"], probeSucceeded: false },
      "127.0.0.1",
      policy,
      checkedAt,
    )).toEqual({ state: "untrusted", checkedAt });

    expect(evaluateDeviceNetwork(
      { addresses: ["192.168.20.71"], probeSucceeded: true },
      "127.0.0.1",
      policy,
      checkedAt,
    ).state).toBe("trusted");
  });

  it("normalizes IPv4-mapped request addresses", () => {
    const policy = createNetworkPolicy("192.168.20.0/24", false);
    expect(evaluateDeviceNetwork(
      { addresses: [] },
      "::ffff:192.168.20.71",
      policy,
      checkedAt,
    ).state).toBe("trusted");
  });

  it("fails fast on an invalid configured CIDR", () => {
    expect(() => createNetworkPolicy("not-a-cidr", false))
      .toThrow("Invalid CIDR in ENVPILOT_CORPORATE_CIDRS");
  });
});
