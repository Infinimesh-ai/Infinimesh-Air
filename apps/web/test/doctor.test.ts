import { describe, expect, it } from "vitest";
import {
  canCaptureLocalTemplate,
  describeDoctorCheck,
  describeTemplateCapturePlatform,
  isDoctorReport,
  type DoctorReport,
} from "../src/doctor";

function reportWithPlatform(levels: Array<"pass" | "fail">): DoctorReport {
  return {
    schema: 1,
    generated_at: "2026-08-24T00:00:00Z",
    target: "ubuntu-26.04-amd64",
    install_ready: levels.every((level) => level === "pass"),
    checks: [
      ["preflight.operatingsystem", levels[0], "Air only supports Ubuntu. (ubuntu)"],
      ["preflight.operatingsystemversion", levels[1], "Air requires Ubuntu 26.04 LTS. (26.04)"],
      ["preflight.architecture", levels[2], "Air only supports the amd64/x86_64 build. (amd64)"],
    ].map(([code, level, summary]) => ({ code, level, summary, remediation: null })),
  };
}

describe("Air Doctor response validation", () => {
  it("accepts the versioned safe report shape", () => {
    expect(isDoctorReport({
      schema: 1,
      generated_at: "2026-08-24T00:00:00Z",
      target: "ubuntu-26.04-amd64",
      install_ready: false,
      checks: [{
        code: "preflight.operating_system",
        level: "fail",
        summary: "Air only supports Ubuntu.",
        remediation: "Use the Ubuntu 26.04 image.",
      }],
    })).toBe(true);
  });

  it("rejects unknown status levels and missing fields", () => {
    expect(isDoctorReport({
      schema: 1,
      generated_at: "2026-08-24T00:00:00Z",
      target: "ubuntu-26.04-amd64",
      install_ready: true,
      checks: [{ code: "x", level: "done", summary: "x", remediation: null }],
    })).toBe(false);
    expect(isDoctorReport({ schema: 1, checks: [] })).toBe(false);
  });

  it("localizes known checks while preserving the observed value", () => {
    expect(describeDoctorCheck({
      code: "preflight.architecture",
      level: "fail",
      summary: "Air only supports the amd64/x86_64 build. (aarch64)",
      remediation: "Air only supports the amd64/x86_64 build.",
    })).toBe("检测到 aarch64；需要 x86_64（amd64）。");
    expect(describeDoctorCheck({
      code: "preflight.rootdisk",
      level: "pass",
      summary: "At least 15 GiB must remain available on the root filesystem. (214.7 GiB)",
      remediation: null,
    })).toContain("214.7 GiB");
  });

  it("uses a precise fallback for components not found on PATH", () => {
    expect(describeDoctorCheck({
      code: "component.rustdesk",
      level: "unavailable",
      summary: "not installed or not on PATH",
      remediation: "Install from a verified compatibility manifest.",
    })).toBe("未检测到组件，或命令不在 PATH 中。");
  });

  it("only enables local template capture after all target platform checks pass", () => {
    expect(canCaptureLocalTemplate(reportWithPlatform(["pass", "pass", "pass"]))).toBe(true);
    expect(canCaptureLocalTemplate(reportWithPlatform(["fail", "fail", "fail"]))).toBe(false);
    expect(canCaptureLocalTemplate(null)).toBe(false);
  });

  it("explains why template capture is blocked", () => {
    const report = reportWithPlatform(["fail", "fail", "fail"]);
    report.checks[0].summary = "Air only supports Ubuntu. (macos)";
    report.checks[1].summary = "Air requires Ubuntu 26.04 LTS. (not detected)";
    report.checks[2].summary = "Air only supports the amd64/x86_64 build. (aarch64)";
    const description = describeTemplateCapturePlatform(report);
    expect(description).toContain("macOS");
    expect(description).toContain("Ubuntu 26.04 LTS");
    expect(description).toContain("aarch64");
  });
});
