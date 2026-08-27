export type NetworkRuntime = {
  schema: 1;
  backend_ready: boolean;
  mode: "inactive" | "openvpn_over_v2raya" | "v2raya_transparent";
  transaction_id: string | null;
  owner_uid: number | null;
  status: string;
  rollback_deadline_unix: number | null;
  verified: boolean;
  reason: string;
};

export type NetworkStatus = {
  policy: {
    schema: 1;
    version: number;
    default_route: "openvpn_over_v2raya" | "v2raya_transparent";
    direct_whitelist: unknown[];
  };
  runtime: NetworkRuntime;
};

export type ImportedOpenVpnProfile = {
  schema: 1;
  connection_id: string;
  name: string;
  owner_uid: number;
  managed_by_air: true;
};

export async function fetchNetworkStatus(signal?: AbortSignal): Promise<NetworkStatus> {
  const payload = await request("/api/air/network", { signal, cache: "no-store" });
  if (!isNetworkStatus(payload)) throw new Error("Air 返回了无法识别的网络状态。");
  return payload;
}

export async function importOpenVpn(name: string, content: string): Promise<ImportedOpenVpnProfile> {
  const payload = await request("/api/air/network/openvpn/import", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name, content }),
  });
  if (!isRecord(payload)
    || payload.schema !== 1
    || typeof payload.connection_id !== "string"
    || typeof payload.name !== "string"
    || typeof payload.owner_uid !== "number"
    || payload.managed_by_air !== true) {
    throw new Error("Air 返回了无法识别的 OpenVPN 导入结果。");
  }
  return payload as ImportedOpenVpnProfile;
}

export async function deactivateNetwork(): Promise<NetworkRuntime> {
  const payload = await request("/api/air/network/deactivate", { method: "POST" });
  if (!isNetworkRuntime(payload)) throw new Error("Air 未确认网络事务已恢复。");
  return payload;
}

export function isNetworkStatus(value: unknown): value is NetworkStatus {
  if (!isRecord(value) || !isRecord(value.policy) || !isNetworkRuntime(value.runtime)) return false;
  return value.policy.schema === 1
    && Number.isSafeInteger(value.policy.version)
    && ["openvpn_over_v2raya", "v2raya_transparent"].includes(String(value.policy.default_route))
    && Array.isArray(value.policy.direct_whitelist);
}

function isNetworkRuntime(value: unknown): value is NetworkRuntime {
  return isRecord(value)
    && value.schema === 1
    && typeof value.backend_ready === "boolean"
    && ["inactive", "openvpn_over_v2raya", "v2raya_transparent"].includes(String(value.mode))
    && (typeof value.transaction_id === "string" || value.transaction_id === null)
    && (typeof value.owner_uid === "number" || value.owner_uid === null)
    && typeof value.status === "string"
    && (typeof value.rollback_deadline_unix === "number" || value.rollback_deadline_unix === null)
    && typeof value.verified === "boolean"
    && typeof value.reason === "string";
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
      : "本机网络操作失败。";
    throw new Error(detail);
  }
  return payload;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
