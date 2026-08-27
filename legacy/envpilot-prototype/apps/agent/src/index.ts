import {
  deviceInventorySchema,
  networkAttestationSchema,
  signedJobSchema,
  stableStringify,
  type DeviceInventory,
  type JobEvent,
  type JobStatus,
  type NetworkAttestation,
  type SignedJob,
} from "@envpilot/protocol";
import { randomUUID, verify } from "node:crypto";
import { access, readFile, rename, writeFile } from "node:fs/promises";
import os from "node:os";
import { delimiter, join, resolve } from "node:path";
import { executeResource } from "./executor.js";
import { waitForServer } from "./server-readiness.js";

interface AgentState {
  deviceId: string;
  deviceToken: string;
  serverPublicKey: string;
}

const serverUrl = process.env.ENVPILOT_SERVER_URL ?? "http://localhost:4310";
const enrollmentToken = process.env.ENVPILOT_ENROLLMENT_TOKEN ?? "dev-enrollment";
const statePath = resolve(process.env.ENVPILOT_AGENT_STATE ?? "../../.envpilot-agent.json");
const corporateProbeUrl = process.env.ENVPILOT_CORPORATE_PROBE_URL;
const executionMode = readExecutionMode(process.env.ENVPILOT_EXECUTION_MODE);
const inventory = await collectInventory();
let probeCache: { at: number; succeeded: boolean } | null = null;
let stopping = false;

process.on("SIGINT", () => { stopping = true; });
process.on("SIGTERM", () => { stopping = true; });

let state = await loadState();
console.log(`EnvPilot agent connecting to ${serverUrl}`);
console.log(`Execution mode: ${executionMode === "apply" ? "apply changes" : "plan only"}`);

let waitingForServer = false;
await waitForServer(serverUrl, {
  isStopping: () => stopping,
  onWaiting: () => {
    waitingForServer = true;
    console.log("Control server is not ready; waiting before enrollment.");
  },
});
if (waitingForServer && !stopping) console.log("Control server is ready.");

while (!stopping) {
  try {
    if (!state) {
      state = await enroll();
      console.log(`Enrolled as ${state.deviceId}`);
    } else if ((await heartbeat(state)) === "rejected") {
      console.warn("Device credentials were rejected; enrolling this installation again.");
      state = await enroll();
      continue;
    }

    const job = await claimJob(state);
    if (job) await executeJob(state, job);
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
  }
  await delay(1_500);
}

console.log("EnvPilot agent stopped.");

async function collectInventory(): Promise<DeviceInventory> {
  const platform = os.platform();
  if (platform !== "darwin" && platform !== "win32" && platform !== "linux") {
    throw new Error(`Unsupported platform: ${platform}`);
  }
  return deviceInventorySchema.parse({
    platform,
    architecture: os.arch(),
    release: os.release(),
    systemVersion: await collectSystemVersion(platform),
    username: os.userInfo().username,
    packageManagers: await detectPackageManagers(platform),
    executionMode,
    hostname: os.hostname(),
    agentVersion: "0.4.0",
  });
}

async function collectSystemVersion(platform: DeviceInventory["platform"]): Promise<string> {
  if (platform !== "linux") return os.version();
  try {
    const contents = await readFile("/etc/os-release", "utf8");
    const value = contents.split("\n").find((line) => line.startsWith("PRETTY_NAME="))?.slice(12);
    if (!value) return os.version();
    return value.startsWith("\"") && value.endsWith("\"")
      ? value.slice(1, -1).replaceAll("\\\"", "\"")
      : value;
  } catch {
    return os.version();
  }
}

async function loadState(): Promise<AgentState | null> {
  try {
    const parsed = JSON.parse(await readFile(statePath, "utf8")) as Partial<AgentState>;
    return parsed.deviceId && parsed.deviceToken && parsed.serverPublicKey
      ? parsed as AgentState
      : null;
  } catch {
    return null;
  }
}

async function enroll(): Promise<AgentState> {
  const network = await collectNetworkAttestation();
  const response = await fetch(`${serverUrl}/api/devices/enroll`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ enrollmentToken, name: inventory.hostname, inventory, network }),
  });
  if (!response.ok) throw new Error(`Enrollment failed: ${response.status}`);
  const enrolled = (await response.json()) as AgentState;
  if (!enrolled.serverPublicKey.includes("BEGIN PUBLIC KEY")) {
    throw new Error("Enrollment response did not contain a valid server public key.");
  }
  const temporaryPath = `${statePath}.tmp`;
  await writeFile(temporaryPath, `${JSON.stringify(enrolled, null, 2)}\n`, { mode: 0o600 });
  await rename(temporaryPath, statePath);
  return enrolled;
}

async function heartbeat(current: AgentState): Promise<"ok" | "rejected"> {
  const network = await collectNetworkAttestation();
  const response = await fetch(`${serverUrl}/api/devices/${current.deviceId}/heartbeat`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ token: current.deviceToken, inventory, network }),
  });
  if (response.ok) return "ok";
  if (response.status === 401 || response.status === 403) return "rejected";
  throw new Error(`Heartbeat failed: ${response.status}`);
}

async function collectNetworkAttestation(): Promise<NetworkAttestation> {
  const addresses = [...new Set(
    Object.values(os.networkInterfaces())
      .flatMap((entries) => entries ?? [])
      .filter((entry) => !entry.internal)
      .map((entry) => entry.address),
  )].sort();

  const probeSucceeded = corporateProbeUrl
    ? await checkCorporateProbe(corporateProbeUrl)
    : undefined;

  return networkAttestationSchema.parse({
    addresses,
    ...(probeSucceeded === undefined ? {} : { probeSucceeded }),
  });
}

async function checkCorporateProbe(url: string): Promise<boolean> {
  if (probeCache && Date.now() - probeCache.at < 10_000) return probeCache.succeeded;
  let succeeded = false;
  try {
    const response = await fetch(url, {
      method: "HEAD",
      redirect: "error",
      signal: AbortSignal.timeout(2_000),
    });
    succeeded = response.ok;
  } catch {
    succeeded = false;
  }
  probeCache = { at: Date.now(), succeeded };
  return succeeded;
}

async function claimJob(current: AgentState): Promise<SignedJob | null> {
  const response = await fetch(`${serverUrl}/api/agent/${current.deviceId}/jobs/claim`, {
    method: "POST",
    headers: { authorization: `Bearer ${current.deviceToken}` },
  });
  if (response.status === 204) return null;
  if (!response.ok) throw new Error(`Failed to claim a job: ${response.status}`);
  const job = signedJobSchema.parse(await response.json());
  if (Date.parse(job.payload.expiresAt) < Date.now()) throw new Error("Received an expired job.");
  if (job.payload.deviceId !== current.deviceId) throw new Error("Received a job for another device.");
  if (!verifySignature(job, current.serverPublicKey)) throw new Error("Job signature verification failed.");
  return job;
}

async function executeJob(current: AgentState, job: SignedJob): Promise<void> {
  await report(current, job.payload.id, undefined, "info", "Agent claimed and verified the Ed25519-signed job.");
  const lease = monitorLease(current, job.payload.id);
  try {
    const credentials = executionMode === "apply"
      ? await resolveJobCredentials(current, job)
      : new Map<string, string>();
    for (const [resourceIndex, resource] of job.payload.template.resources.entries()) {
      lease.assertActive();
      const result = await executeResource(resource, {
        mode: executionMode,
        platform: inventory.platform,
        homeDirectory: process.env.ENVPILOT_TARGET_HOME,
        credentials,
        signal: lease.signal,
        projectRoot: process.env.ENVPILOT_PROJECT_ROOT,
        allowedRoots: (process.env.ENVPILOT_ALLOWED_ROOTS ?? "")
          .split(delimiter)
          .map((value) => value.trim())
          .filter(Boolean),
      });
      await report(
        current,
        job.payload.id,
        undefined,
        result.level,
        result.message,
        resourceIndex,
      );
    }
    if ((await renewLease(current, job.payload.id)) === "cancelled") {
      await report(current, job.payload.id, undefined, "info", "Execution stopped after operator cancellation.");
      return;
    }
    await report(
      current,
      job.payload.id,
      "succeeded",
      "success",
      executionMode === "apply"
        ? "Configuration applied and verified by the Agent."
        : "Plan completed and verified. No host configuration was changed.",
    );
  } catch (error) {
    if (lease.cancelled) {
      await report(current, job.payload.id, undefined, "info", "Execution stopped after operator cancellation.");
      return;
    }
    const message = error instanceof Error ? error.message : "Unknown execution error";
    try {
      await report(current, job.payload.id, "failed", "error", message);
    } catch {
      console.error(`Unable to report failure for ${job.payload.id}: ${message}`);
    }
  } finally {
    lease.stop();
  }
}

async function resolveJobCredentials(
  current: AgentState,
  job: SignedJob,
): Promise<ReadonlyMap<string, string>> {
  const refs = [...new Set(job.payload.template.resources.flatMap((resource) => {
    if ((resource.type === "environment" || resource.type === "llm_config")
      && resource.credentialRef) {
      return [resource.credentialRef];
    }
    return [];
  }))];
  if (refs.length === 0) return new Map();
  const response = await fetchWithRetry(
    `${serverUrl}/api/agent/${current.deviceId}/jobs/${job.payload.id}/credentials`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ deviceToken: current.deviceToken, refs }),
    },
  );
  if (!response.ok) throw new Error(`Failed to resolve managed credentials: ${response.status}`);
  const body = await response.json() as { credentials?: Array<{ ref?: unknown; value?: unknown }> };
  if (!Array.isArray(body.credentials) || body.credentials.length !== refs.length) {
    throw new Error("Credential response did not match the signed job.");
  }
  const resolved = new Map<string, string>();
  for (const credential of body.credentials) {
    if (typeof credential.ref !== "string" || typeof credential.value !== "string"
      || !refs.includes(credential.ref) || resolved.has(credential.ref)) {
      throw new Error("Credential response contained an invalid entry.");
    }
    resolved.set(credential.ref, credential.value);
  }
  return resolved;
}

function monitorLease(current: AgentState, jobId: string): {
  signal: AbortSignal;
  readonly cancelled: boolean;
  assertActive(): void;
  stop(): void;
} {
  const controller = new AbortController();
  let cancelled = false;
  let leaseError: Error | null = null;
  let renewing = false;
  const timer = setInterval(() => {
    if (renewing) return;
    renewing = true;
    void renewLease(current, jobId)
      .then((status) => {
        if (status === "cancelled") {
          cancelled = true;
          controller.abort();
        }
      })
      .catch((error) => {
        leaseError = error instanceof Error ? error : new Error("Job lease renewal failed.");
        controller.abort();
      })
      .finally(() => { renewing = false; });
  }, 5_000);
  return {
    signal: controller.signal,
    get cancelled() { return cancelled; },
    assertActive() {
      if (cancelled) throw new Error("Job was cancelled.");
      if (leaseError) throw leaseError;
    },
    stop() { clearInterval(timer); },
  };
}

async function renewLease(current: AgentState, jobId: string): Promise<JobStatus> {
  const response = await fetchWithRetry(`${serverUrl}/api/agent/${current.deviceId}/jobs/${jobId}/lease`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ deviceToken: current.deviceToken }),
  });
  if (!response.ok) throw new Error(`Failed to renew job lease: ${response.status}`);
  return ((await response.json()) as { status: JobStatus }).status;
}

async function report(
  current: AgentState,
  jobId: string,
  status: JobStatus | undefined,
  level: JobEvent["level"],
  message: string,
  resourceIndex?: number,
): Promise<void> {
  const event: JobEvent = {
    id: `event_${randomUUID()}`,
    jobId,
    at: new Date().toISOString(),
    level,
    message,
    ...(resourceIndex === undefined ? {} : { resourceIndex }),
  };
  const response = await fetchWithRetry(`${serverUrl}/api/jobs/${jobId}/events`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ deviceToken: current.deviceToken, status, event }),
  });
  if (!response.ok) throw new Error(`Failed to report job event: ${response.status}`);
}

function verifySignature(job: SignedJob, publicKey: string): boolean {
  return verify(
    null,
    Buffer.from(stableStringify(job.payload)),
    publicKey,
    Buffer.from(job.signature, "base64"),
  );
}

async function fetchWithRetry(url: string, init: RequestInit): Promise<Response> {
  let lastError: unknown;
  for (let attempt = 1; attempt <= 3; attempt += 1) {
    try {
      const response = await fetch(url, init);
      if (response.status < 500) return response;
      lastError = new Error(`Server returned ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(attempt * 350);
  }
  throw lastError instanceof Error ? lastError : new Error("Request failed after retries.");
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

function readExecutionMode(value: string | undefined): "plan" | "apply" {
  if (value === undefined || value === "apply") return "apply";
  if (value === "plan") return "plan";
  throw new Error("ENVPILOT_EXECUTION_MODE must be either apply or plan.");
}

async function detectPackageManagers(
  platform: DeviceInventory["platform"],
): Promise<Array<"brew" | "winget" | "apt" | "dnf">> {
  const candidates = platform === "darwin"
    ? ["brew"] as const
    : platform === "win32" ? ["winget"] as const : ["apt", "dnf"] as const;
  const detected = await Promise.all(candidates.map(async (manager) => ({
    manager,
    available: await executableAvailable(manager, platform),
  })));
  return detected.filter((entry) => entry.available).map((entry) => entry.manager);
}

async function executableAvailable(name: string, platform: DeviceInventory["platform"]): Promise<boolean> {
  const pathValue = process.env.PATH;
  if (!pathValue) return false;
  const suffixes = platform === "win32" ? [".exe", ".cmd", ".bat", ""] : [""];
  for (const directory of pathValue.split(delimiter).filter(Boolean)) {
    for (const suffix of suffixes) {
      try { await access(join(directory, `${name}${suffix}`)); return true; } catch { /* Keep searching. */ }
    }
  }
  return false;
}
