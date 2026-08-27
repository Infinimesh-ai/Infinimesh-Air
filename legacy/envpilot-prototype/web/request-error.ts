export const CONTROL_SERVER_UNREACHABLE = "无法连接控制服务器，请检查公司内网或安全隧道后重试";

export type RequestFailure = {
  kind: "connection" | "application";
  message: string;
};

export function describeRequestFailure(cause: unknown, fallback: string): RequestFailure {
  if (isConnectionFailure(cause)) {
    return { kind: "connection", message: CONTROL_SERVER_UNREACHABLE };
  }

  return {
    kind: "application",
    message: cause instanceof Error && cause.message.trim() ? cause.message : fallback,
  };
}

function isConnectionFailure(cause: unknown): boolean {
  if (cause instanceof TypeError) {
    return /fetch|network|load failed/i.test(cause.message);
  }

  return cause instanceof DOMException
    && (cause.name === "AbortError" || cause.name === "TimeoutError");
}
