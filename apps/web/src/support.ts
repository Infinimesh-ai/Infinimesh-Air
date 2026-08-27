export type SupportStatus = {
  rustdesk: string | null;
  session: {
    id: string;
    session_type: "wayland" | "x11";
    active: boolean;
    remote: boolean;
  } | null;
  system_service_enabled: boolean | null;
  system_service_running: boolean | null;
  unattended_access: string;
  support_active: boolean;
  privacy: string;
};

export async function fetchSupportStatus(signal?: AbortSignal): Promise<SupportStatus> {
  const payload = await request("/api/air/support", { signal, cache: "no-store" });
  if (!isSupportStatus(payload)) throw new Error("Air 返回了无法识别的远程支持状态。");
  return payload;
}

export async function setSupportActive(active: boolean): Promise<void> {
  const payload = await request("/api/air/support", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ action: active ? "start" : "stop" }),
  });
  if (!isRecord(payload) || payload.ok !== true) {
    throw new Error("Air 未确认远程支持状态变更。");
  }
}

export function isSupportStatus(value: unknown): value is SupportStatus {
  if (!isRecord(value)) return false;
  const session = value.session;
  const sessionValid = session === null || (isRecord(session)
    && typeof session.id === "string"
    && ["wayland", "x11"].includes(String(session.session_type))
    && typeof session.active === "boolean"
    && typeof session.remote === "boolean");
  return (typeof value.rustdesk === "string" || value.rustdesk === null)
    && sessionValid
    && (typeof value.system_service_enabled === "boolean" || value.system_service_enabled === null)
    && (typeof value.system_service_running === "boolean" || value.system_service_running === null)
    && typeof value.unattended_access === "string"
    && typeof value.support_active === "boolean"
    && typeof value.privacy === "string";
}

async function request(path: string, init?: RequestInit): Promise<unknown> {
  let response: Response;
  try {
    response = await fetch(path, init);
  } catch {
    throw new Error("无法连接本机 Air 服务。请确认服务正在运行后重试。");
  }
  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const detail = isRecord(payload) && typeof payload.error === "string"
      ? payload.error
      : "本机远程支持操作失败。";
    throw new Error(detail);
  }
  return payload;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
