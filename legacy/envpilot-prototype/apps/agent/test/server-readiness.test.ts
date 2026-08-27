import { describe, expect, it, vi } from "vitest";
import { waitForServer } from "../src/server-readiness.js";

describe("server readiness", () => {
  it("waits through a transient startup failure without surfacing an error", async () => {
    let attempts = 0;
    const onWaiting = vi.fn();
    const pause = vi.fn(async () => undefined);
    const fetchImpl: typeof fetch = async () => {
      attempts += 1;
      if (attempts === 1) throw new Error("connection refused");
      return new Response(null, { status: 204 });
    };

    const ready = await waitForServer("http://localhost:4310/", {
      fetchImpl,
      onWaiting,
      pause,
      requestTimeoutMs: 10,
      retryDelayMs: 5,
    });

    expect(ready).toBe(true);
    expect(attempts).toBe(2);
    expect(onWaiting).toHaveBeenCalledTimes(1);
    expect(pause).toHaveBeenCalledWith(5);
  });

  it("stops waiting when the agent is shutting down", async () => {
    let stopping = false;
    const ready = await waitForServer("http://localhost:4310", {
      fetchImpl: async () => new Response(null, { status: 503 }),
      isStopping: () => stopping,
      pause: async () => { stopping = true; },
      requestTimeoutMs: 10,
      retryDelayMs: 0,
    });

    expect(ready).toBe(false);
  });
});
