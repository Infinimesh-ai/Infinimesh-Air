import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { executeResource } from "../src/executor.js";
import type { CommandRunner, CommandSpec } from "../src/command.js";

describe("allowlisted executor", () => {
  it("keeps plan output free of credential references", async () => {
    const result = await executeResource(
      { type: "environment", name: "API_KEY", credentialRef: "secret://test/key", scope: "user" },
      { mode: "plan" },
    );
    expect(result.message).toContain("[plan]");
    expect(result.message).not.toContain("secret://test/key");
  });

  it("persists a managed Unix environment without putting the secret in shell profiles", async () => {
    const homeDirectory = await mkdtemp(join(os.tmpdir(), "envpilot-executor-"));
    try {
      const result = await executeResource(
        { type: "environment", name: "API_KEY", credentialRef: "secret://test/key", scope: "user" },
        {
          mode: "apply",
          platform: "linux",
          homeDirectory,
          credentials: new Map([["secret://test/key", "value-with-'quote"]]),
        },
      );
      expect(result.level).toBe("success");
      expect(await readFile(join(homeDirectory, ".config", "envpilot", "environment"), "utf8"))
        .toContain("export API_KEY='value-with-'\\''quote'");
      const profile = await readFile(join(homeDirectory, ".profile"), "utf8");
      expect(profile).toContain("EnvPilot environment");
      expect(profile).not.toContain("value-with");
    } finally {
      await rm(homeDirectory, { recursive: true, force: true });
    }
  });

  it("passes a Windows secret through the child environment instead of command arguments", async () => {
    const calls: CommandSpec[] = [];
    const runner: CommandRunner = vi.fn(async (spec) => {
      calls.push(spec);
      return { stdout: "", stderr: "" };
    });
    await executeResource(
      { type: "environment", name: "API_KEY", credentialRef: "secret://test/key", scope: "user" },
      {
        mode: "apply",
        platform: "win32",
        credentials: new Map([["secret://test/key", "windows-secret"]]),
        commandExists: async (name) => name === "powershell.exe",
        runner,
      },
    );
    expect(calls).toHaveLength(1);
    expect(calls[0]?.args?.join(" ")).not.toContain("windows-secret");
    expect(calls[0]?.environment?.ENVPILOT_ENV_VALUE).toBe("windows-secret");
    expect(calls[0]?.redact).toContain("windows-secret");
  });

  it("refuses to overwrite a corrupted managed environment state", async () => {
    const homeDirectory = await mkdtemp(join(os.tmpdir(), "envpilot-corrupt-"));
    const stateDirectory = join(homeDirectory, ".config", "envpilot");
    try {
      await mkdir(stateDirectory, { recursive: true });
      await writeFile(join(stateDirectory, "environment.json"), "not-json\n");
      await expect(executeResource(
        { type: "environment", name: "API_KEY", credentialRef: "secret://test/key", scope: "user" },
        {
          mode: "apply",
          platform: "linux",
          homeDirectory,
          credentials: new Map([["secret://test/key", "new-secret"]]),
        },
      )).rejects.toThrow();
      expect(await readFile(join(stateDirectory, "environment.json"), "utf8")).toBe("not-json\n");
    } finally {
      await rm(homeDirectory, { recursive: true, force: true });
    }
  });

  it("maps approved Windows packages to winget without a shell", async () => {
    const calls: CommandSpec[] = [];
    await executeResource(
      { type: "package", name: "git", manager: "auto" },
      {
        mode: "apply",
        platform: "win32",
        commandExists: async (name) => name === "winget",
        runner: async (spec) => { calls.push(spec); return { stdout: "", stderr: "" }; },
      },
    );
    expect(calls[0]).toMatchObject({
      command: "winget",
      args: expect.arrayContaining(["--id", "Git.Git", "--silent"]),
    });
  });

  it("rejects packages outside the approved catalog", async () => {
    await expect(executeResource(
      { type: "package", name: "untrusted-tool", manager: "auto" },
      {
        mode: "apply",
        platform: "linux",
        commandExists: async (name) => name === "apt",
        runner: async () => ({ stdout: "", stderr: "" }),
      },
    )).rejects.toThrow("approved apt package catalog");
  });

  it("rejects repository targets outside approved roots", async () => {
    const homeDirectory = await mkdtemp(join(os.tmpdir(), "envpilot-home-"));
    try {
      await expect(executeResource(
        { type: "repository", url: "https://github.com/company/app.git", directory: "/outside/app" },
        {
          mode: "apply",
          platform: "linux",
          homeDirectory,
          commandExists: async (name) => name === "git",
          runner: async () => ({ stdout: "", stderr: "" }),
        },
      )).rejects.toThrow("outside the Agent's approved roots");
    } finally {
      await rm(homeDirectory, { recursive: true, force: true });
    }
  });

  it("writes model metadata without the API key", async () => {
    const homeDirectory = await mkdtemp(join(os.tmpdir(), "envpilot-llm-"));
    try {
      await executeResource(
        {
          type: "llm_config",
          provider: "openai-compatible",
          model: "company-default",
          baseUrl: "https://models.company.example/v1",
          credentialRef: "secret://test/llm-key",
        },
        {
          mode: "apply",
          platform: "linux",
          homeDirectory,
          credentials: new Map([["secret://test/llm-key", "model-secret"]]),
        },
      );
      const modelConfig = await readFile(join(homeDirectory, ".config", "envpilot", "llm.json"), "utf8");
      expect(modelConfig).toContain("company-default");
      expect(modelConfig).not.toContain("model-secret");
      expect(modelConfig).not.toContain("secret://");
    } finally {
      await rm(homeDirectory, { recursive: true, force: true });
    }
  });
});
