import { describe, expect, it } from "vitest";
import { isSupportStatus } from "../src/support";

describe("remote support status", () => {
  it("accepts metadata without RustDesk credentials", () => {
    expect(isSupportStatus({
      rustdesk: "rustdesk 1.4",
      session: { id: "2", session_type: "wayland", active: true, remote: false },
      system_service_enabled: false,
      system_service_running: false,
      unattended_access: "system_service_disabled",
      support_active: true,
      privacy: "credentials are not read",
    })).toBe(true);
  });

  it("rejects remote and unknown desktop session shapes", () => {
    expect(isSupportStatus({
      rustdesk: null,
      session: { id: "2", session_type: "tty", active: true, remote: false },
      system_service_enabled: null,
      system_service_running: null,
      unattended_access: "disabled",
      support_active: false,
      privacy: "local",
    })).toBe(false);
  });
});
