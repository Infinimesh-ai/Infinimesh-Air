import { describe, expect, it } from "vitest";
import {
  CONTROL_SERVER_UNREACHABLE,
  describeRequestFailure,
} from "../src/request-error.js";

describe("request error presentation", () => {
  it("replaces browser fetch errors with an actionable connection message", () => {
    expect(describeRequestFailure(new TypeError("Failed to fetch"), "加载失败"))
      .toEqual({ kind: "connection", message: CONTROL_SERVER_UNREACHABLE });
  });

  it("classifies request timeouts as connection failures", () => {
    expect(describeRequestFailure(new DOMException("Timed out", "TimeoutError"), "加载失败"))
      .toEqual({ kind: "connection", message: CONTROL_SERVER_UNREACHABLE });
  });

  it("keeps server and validation errors intact", () => {
    expect(describeRequestFailure(new Error("操作员令牌无效"), "加载失败"))
      .toEqual({ kind: "application", message: "操作员令牌无效" });
  });

  it("uses the operation fallback for non-error values", () => {
    expect(describeRequestFailure(null, "模板导入失败"))
      .toEqual({ kind: "application", message: "模板导入失败" });
  });
});
