import { describe, expect, it } from "vitest";
import { isNetworkStatus } from "../src/network";

describe("protected network status", () => {
  it("accepts independently verified inactive state", () => {
    expect(isNetworkStatus({
      policy: { schema: 1, version: 1, default_route: "openvpn_over_v2raya", direct_whitelist: [] },
      runtime: {
        schema: 1,
        backend_ready: false,
        mode: "inactive",
        transaction_id: null,
        owner_uid: null,
        status: "inactive",
        rollback_deadline_unix: null,
        verified: true,
        reason: "no active transaction",
      },
    })).toBe(true);
  });

  it("rejects a runtime that omits rollback verification", () => {
    expect(isNetworkStatus({
      policy: { schema: 1, version: 1, default_route: "openvpn_over_v2raya", direct_whitelist: [] },
      runtime: {
        schema: 1,
        backend_ready: true,
        mode: "openvpn_over_v2raya",
        transaction_id: "network-12345678",
        owner_uid: 1000,
        status: "confirmed",
        rollback_deadline_unix: 100,
        reason: "active",
      },
    })).toBe(false);
  });
});
