export type WorkspaceEntry = {
  path: string;
  added_at: string;
};

export type WorkspaceStore = {
  schema: 1;
  workspaces: WorkspaceEntry[];
};

export async function fetchWorkspaces(signal?: AbortSignal): Promise<WorkspaceStore> {
  const payload = await request("/api/air/workspaces", { signal, cache: "no-store" });
  if (!isWorkspaceStore(payload)) throw new Error("Air 返回了无法识别的 Workspace 列表。");
  return payload;
}

export async function createWorkspace(name: string): Promise<WorkspaceEntry> {
  const payload = await request("/api/air/workspaces/create", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name }),
  });
  if (!isWorkspaceEntry(payload)) throw new Error("Air 返回了无法识别的 Workspace。");
  return payload;
}

export async function addWorkspace(path: string): Promise<WorkspaceEntry> {
  const payload = await request("/api/air/workspaces/add", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ path }),
  });
  if (!isWorkspaceEntry(payload)) throw new Error("Air 返回了无法识别的 Workspace。");
  return payload;
}

export async function removeWorkspace(path: string): Promise<WorkspaceEntry> {
  const payload = await request("/api/air/workspaces", {
    method: "DELETE",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ path }),
  });
  if (!isWorkspaceEntry(payload)) throw new Error("Air 返回了无法识别的撤销结果。");
  return payload;
}

export function isWorkspaceStore(value: unknown): value is WorkspaceStore {
  return isRecord(value)
    && value.schema === 1
    && Array.isArray(value.workspaces)
    && value.workspaces.every(isWorkspaceEntry);
}

function isWorkspaceEntry(value: unknown): value is WorkspaceEntry {
  return isRecord(value)
    && typeof value.path === "string"
    && value.path.startsWith("/")
    && typeof value.added_at === "string";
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
      : "本机 Workspace 操作失败。";
    throw new Error(detail);
  }
  return payload;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
