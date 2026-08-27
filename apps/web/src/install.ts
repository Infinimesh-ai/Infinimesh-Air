export type AutomaticInstallStatus = {
  schema: number;
  updated_at?: number;
  status: "not_started" | "applying" | "paused" | "awaiting_input" | "complete";
  phase: string;
  detail: string;
};

export async function fetchInstallStatus(signal?: AbortSignal): Promise<AutomaticInstallStatus> {
  const response = await fetch("/api/air/install-status", { signal, cache: "no-store" });
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok || !isAutomaticInstallStatus(payload)) {
    throw new Error("无法读取自动配置进度。请确认 air-agentd 正在运行。");
  }
  return payload;
}

export async function retryAutomaticInstall(): Promise<void> {
  const response = await fetch("/api/air/repair", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: "{}",
  });
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const detail = isRecord(payload) && typeof payload.error === "string"
      ? payload.error
      : "无法继续自动配置。";
    throw new Error(detail);
  }
}

export function isAutomaticInstallStatus(value: unknown): value is AutomaticInstallStatus {
  if (!isRecord(value)) return false;
  return value.schema === 1
    && ["not_started", "applying", "paused", "awaiting_input", "complete"].includes(String(value.status))
    && typeof value.phase === "string"
    && typeof value.detail === "string"
    && (value.updated_at === undefined || typeof value.updated_at === "number");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
