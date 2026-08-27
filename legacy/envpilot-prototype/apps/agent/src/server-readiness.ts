export interface ServerReadinessOptions {
  fetchImpl?: typeof fetch;
  isStopping?: () => boolean;
  onWaiting?: () => void;
  pause?: (milliseconds: number) => Promise<void>;
  requestTimeoutMs?: number;
  retryDelayMs?: number;
}

export async function waitForServer(
  serverUrl: string,
  options: ServerReadinessOptions = {},
): Promise<boolean> {
  const fetchImpl = options.fetchImpl ?? fetch;
  const isStopping = options.isStopping ?? (() => false);
  const pause = options.pause ?? delay;
  const requestTimeoutMs = options.requestTimeoutMs ?? 2_000;
  const retryDelayMs = options.retryDelayMs ?? 1_000;
  const healthUrl = `${serverUrl.replace(/\/+$/, "")}/api/health`;
  let waitingReported = false;

  while (!isStopping()) {
    try {
      const response = await fetchImpl(healthUrl, {
        method: "GET",
        signal: AbortSignal.timeout(requestTimeoutMs),
      });
      if (response.ok) return true;
    } catch {
      // Startup ordering and transient network failures are retried below.
    }

    if (!waitingReported) {
      options.onWaiting?.();
      waitingReported = true;
    }
    await pause(retryDelayMs);
  }

  return false;
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}
