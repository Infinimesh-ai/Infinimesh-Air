export type InputStatus = {
  ibus: string | null;
  rime_deployer: string | null;
  managed_patch_verified: boolean;
  managed_patch_detail: string;
  managed_base_files: number;
  preserved_local_base_files: number;
  note: string;
};

export type InputRepairResult = {
  schema: 1;
  preserved_local_files: string[];
  replaced_local_files: string[];
  patch_verified: boolean;
};

export async function fetchInputStatus(signal?: AbortSignal): Promise<InputStatus> {
  const payload = await request("/api/air/input", { signal, cache: "no-store" });
  if (!isInputStatus(payload)) {
    throw new Error("Air 返回了无法识别的输入法状态。");
  }
  return payload;
}

export async function repairInput(replaceExisting: boolean): Promise<InputRepairResult> {
  const payload = await request("/api/air/input/repair", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ replace_existing: replaceExisting }),
  });
  if (!isInputRepairResult(payload)) {
    throw new Error("Air 返回了无法识别的输入法修复结果。");
  }
  return payload;
}

export function isInputStatus(value: unknown): value is InputStatus {
  return isRecord(value)
    && (typeof value.ibus === "string" || value.ibus === null)
    && (typeof value.rime_deployer === "string" || value.rime_deployer === null)
    && typeof value.managed_patch_verified === "boolean"
    && typeof value.managed_patch_detail === "string"
    && Number.isSafeInteger(value.managed_base_files)
    && Number.isSafeInteger(value.preserved_local_base_files)
    && typeof value.note === "string";
}

export function isInputRepairResult(value: unknown): value is InputRepairResult {
  return isRecord(value)
    && value.schema === 1
    && Array.isArray(value.preserved_local_files)
    && value.preserved_local_files.every((item) => typeof item === "string")
    && Array.isArray(value.replaced_local_files)
    && value.replaced_local_files.every((item) => typeof item === "string")
    && value.patch_verified === true;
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
      : "本机输入法操作失败。";
    throw new Error(detail);
  }
  return payload;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
