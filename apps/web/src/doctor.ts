export type DoctorLevel = "pass" | "warn" | "fail" | "unavailable";

export type DoctorCheck = {
  code: string;
  level: DoctorLevel;
  summary: string;
  remediation: string | null;
};

export type DoctorReport = {
  schema: number;
  generated_at: string;
  target: string;
  install_ready: boolean;
  checks: DoctorCheck[];
};

const capturePlatformChecks = [
  "preflight.operatingsystem",
  "preflight.operatingsystemversion",
  "preflight.architecture",
] as const;

const preflightDescriptions: Record<string, (observed: string | null) => string> = {
  "preflight.operatingsystem": (observed) => observed
    ? `检测到 ${platformName(observed)}，Air 仅支持 Ubuntu。`
    : "未识别到操作系统；Air 仅支持 Ubuntu。",
  "preflight.operatingsystemversion": (observed) => observed
    ? `检测到系统版本 ${observed}；需要 Ubuntu 26.04 LTS。`
    : "未检测到 Ubuntu 26.04 LTS。",
  "preflight.architecture": (observed) => observed
    ? `检测到 ${observed}；需要 x86_64（amd64）。`
    : "未识别到处理器架构；需要 x86_64（amd64）。",
  "preflight.desktop": (observed) => isMissing(observed)
    ? "未检测到 GNOME Desktop 会话。"
    : `检测到桌面会话 ${observed}；需要 GNOME Desktop。`,
  "preflight.systemdusersession": (observed) => isMissing(observed)
    ? "未检测到 systemd 用户会话；air-agentd 与 Happy 依赖该会话。"
    : `systemd 用户会话：${observed}。`,
  "preflight.rootdisk": (observed) => observed
    ? `根分区可用 ${observed}；要求至少保留 15 GiB。`
    : "无法读取根分区可用空间；要求至少保留 15 GiB。",
  "preflight.systemtime": (observed) => observed
    ? `本机时间：${observed}；TLS 与签名验证前必须准确。`
    : "无法读取本机时间；TLS 与签名验证前必须校准时间。",
  "preflight.memory": (observed) => observed
    ? `检测到 ${observed} 内存；低于 8 GiB 可能影响桌面与 Agent 稳定性。`
    : "无法读取内存容量；建议至少 8 GiB。",
  "preflight.displaysession": (observed) => isMissing(observed)
    ? "未检测到 Wayland 会话；Air 不会自动切换到 X11。"
    : `显示会话：${observed}；Air 默认支持 Wayland。`,
};

export const DOCTOR_UNAVAILABLE = "无法读取本机 Air 状态。请确认 airctl 已构建，然后重新启动服务。";

export async function fetchDoctor(signal?: AbortSignal): Promise<DoctorReport> {
  let response: Response;
  try {
    response = await fetch("/api/air/doctor", { signal, cache: "no-store" });
  } catch {
    throw new Error(DOCTOR_UNAVAILABLE);
  }

  const payload: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const message = isRecord(payload) && typeof payload.error === "string"
      ? payload.error
      : DOCTOR_UNAVAILABLE;
    throw new Error(message);
  }
  if (!isDoctorReport(payload)) {
    throw new Error("airctl 返回了无法识别的状态数据。请升级本机 Air 组件后重试。");
  }
  return payload;
}

export function describeDoctorCheck(check: DoctorCheck): string {
  const describe = preflightDescriptions[check.code];
  if (describe) return describe(observedValue(check.summary));
  if (check.code.startsWith("component.") && check.summary === "not installed or not on PATH") {
    return "未检测到组件，或命令不在 PATH 中。";
  }
  return check.summary;
}

export function canCaptureLocalTemplate(report: DoctorReport | null): boolean {
  if (!report) return false;
  return capturePlatformChecks.every((code) =>
    report.checks.some((check) => check.code === code && check.level === "pass"));
}

export function describeTemplateCapturePlatform(report: DoctorReport | null): string {
  if (!report) {
    return "尚未确认本机系统。完成检查前不会读取或保存任何配置。";
  }
  if (canCaptureLocalTemplate(report)) {
    return "已确认 Ubuntu 26.04 LTS x86_64，可以安全抓取本机配置。";
  }

  const failures = report.checks.filter((check) =>
    capturePlatformChecks.includes(check.code as typeof capturePlatformChecks[number])
      && check.level !== "pass");
  return failures.length > 0
    ? failures.map(describeDoctorCheck).join(" ")
    : "无法确认本机是否为 Ubuntu 26.04 LTS x86_64，抓取已暂停。";
}

export function isDoctorReport(value: unknown): value is DoctorReport {
  if (!isRecord(value)) return false;
  return value.schema === 1
    && typeof value.generated_at === "string"
    && typeof value.target === "string"
    && typeof value.install_ready === "boolean"
    && Array.isArray(value.checks)
    && value.checks.every(isDoctorCheck);
}

function isDoctorCheck(value: unknown): value is DoctorCheck {
  if (!isRecord(value)) return false;
  return typeof value.code === "string"
    && ["pass", "warn", "fail", "unavailable"].includes(String(value.level))
    && typeof value.summary === "string"
    && (value.remediation === null || typeof value.remediation === "string");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function observedValue(summary: string): string | null {
  const match = summary.match(/\s\(([^()]*)\)\s*$/);
  const value = match?.[1]?.trim();
  return value || null;
}

function isMissing(value: string | null) {
  return value === null || value.toLowerCase() === "not detected";
}

function platformName(value: string) {
  return { macos: "macOS", windows: "Windows", linux: "Linux" }[value.toLowerCase()] ?? value;
}
