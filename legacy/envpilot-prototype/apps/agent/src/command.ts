import { spawn } from "node:child_process";

export interface CommandSpec {
  command: string;
  args?: string[];
  cwd?: string;
  environment?: NodeJS.ProcessEnv;
  signal?: AbortSignal;
  timeoutMs?: number;
  redact?: string[];
}

export interface CommandResult {
  stdout: string;
  stderr: string;
}

export type CommandRunner = (spec: CommandSpec) => Promise<CommandResult>;

const outputLimit = 64 * 1024;

export const runCommand: CommandRunner = async (spec) => new Promise((resolve, reject) => {
  const child = spawn(spec.command, spec.args ?? [], {
    cwd: spec.cwd,
    env: spec.environment,
    shell: false,
    windowsHide: true,
    stdio: ["ignore", "pipe", "pipe"],
  });
  let stdout = "";
  let stderr = "";
  let settled = false;

  const append = (current: string, chunk: Buffer): string =>
    `${current}${chunk.toString("utf8")}`.slice(-outputLimit);
  child.stdout.on("data", (chunk: Buffer) => { stdout = append(stdout, chunk); });
  child.stderr.on("data", (chunk: Buffer) => { stderr = append(stderr, chunk); });

  const finish = (error?: Error) => {
    if (settled) return;
    settled = true;
    clearTimeout(timeout);
    spec.signal?.removeEventListener("abort", abort);
    if (error) reject(error);
    else resolve({ stdout, stderr });
  };
  const abort = () => {
    child.kill();
    finish(new Error("Command cancelled."));
  };
  const timeout = setTimeout(() => {
    child.kill();
    finish(new Error(`Command timed out after ${spec.timeoutMs ?? 600_000} ms.`));
  }, spec.timeoutMs ?? 600_000);

  if (spec.signal?.aborted) abort();
  else spec.signal?.addEventListener("abort", abort, { once: true });

  child.once("error", (error) => finish(error));
  child.once("close", (code, signal) => {
    if (code === 0) return finish();
    const detail = redact(`${stderr || stdout}`.trim(), spec.redact ?? []);
    finish(new Error(
      `${spec.command} failed${code === null ? ` (${signal ?? "terminated"})` : ` with exit code ${code}`}`
      + `${detail ? `: ${detail}` : "."}`,
    ));
  });
});

function redact(value: string, secrets: string[]): string {
  return secrets
    .filter(Boolean)
    .reduce((result, secret) => result.split(secret).join("[redacted]"), value)
    .slice(0, 1_000);
}
