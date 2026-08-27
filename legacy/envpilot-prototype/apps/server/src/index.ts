import {
  deviceInventorySchema,
  jobEventSchema,
  llmProviderSchema,
  networkAttestationSchema,
  templateSchema,
  type Job,
  type JobPayload,
} from "@envpilot/protocol";
import cors from "@fastify/cors";
import Fastify, { type FastifyRequest } from "fastify";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { chmod, mkdir } from "node:fs/promises";
import { join, resolve } from "node:path";
import { z } from "zod";
import { loadSigningIdentity } from "./signing.js";
import { loadCredentialVault } from "./credentials.js";
import { discoverLlmModels, LlmConnectionError } from "./llm.js";
import { createNetworkPolicy, evaluateDeviceNetwork } from "./network.js";
import { SqliteStore } from "./store.js";

const port = Number(process.env.ENVPILOT_SERVER_PORT ?? 4310);
const enrollmentToken = process.env.ENVPILOT_ENROLLMENT_TOKEN ?? "dev-enrollment";
const operatorToken = process.env.ENVPILOT_OPERATOR_TOKEN;
const operatorId = process.env.ENVPILOT_OPERATOR_ID?.trim().slice(0, 120) || "operator";
const allowInsecureCredentialTransport = process.env.ENVPILOT_ALLOW_INSECURE_CREDENTIAL_TRANSPORT === "true";
const requireCorporateProbe = z.enum(["true", "false"])
  .default("false")
  .parse(process.env.ENVPILOT_REQUIRE_CORPORATE_PROBE) === "true";
const networkPolicy = createNetworkPolicy(
  process.env.ENVPILOT_CORPORATE_CIDRS,
  requireCorporateProbe,
);
const dataDirectory = resolve(process.env.ENVPILOT_DATA_DIR ?? "../../.envpilot-data");
await mkdir(dataDirectory, { recursive: true, mode: 0o700 });
const llmAllowedHosts = (process.env.ENVPILOT_LLM_ALLOWED_HOSTS ?? "")
  .split(",")
  .map((value) => value.trim())
  .filter(Boolean);

const databasePath = join(dataDirectory, "envpilot.db");
const store = new SqliteStore(databasePath);
await chmod(databasePath, 0o600);
const signing = await loadSigningIdentity(dataDirectory);
const credentialVault = await loadCredentialVault(dataDirectory);
const app = Fastify({ logger: { level: process.env.ENVPILOT_LOG_LEVEL ?? "warn" } });

await app.register(cors, {
  origin: ["http://localhost:5173", "http://127.0.0.1:5173"],
});

const operatorRoutes = new Set([
  "GET /api/state",
  "POST /api/llm/models",
  "POST /api/templates",
  "POST /api/templates/create",
  "POST /api/templates/create-managed",
  "DELETE /api/templates/:templateId",
  "POST /api/jobs",
  "POST /api/jobs/:jobId/cancel",
  "POST /api/jobs/:jobId/retry",
]);

app.addHook("preHandler", async (request, reply) => {
  const route = `${request.method} ${request.routeOptions.url}`;
  if (!operatorToken || !operatorRoutes.has(route)) return;
  const token = readBearerToken(request.headers.authorization);
  if (!token || !safeEqual(token, operatorToken)) {
    return reply.status(401).send({ error: "Operator authentication required" });
  }
});

const enrollmentSchema = z.object({
  enrollmentToken: z.string(),
  name: z.string().min(1).max(80),
  inventory: deviceInventorySchema,
  network: networkAttestationSchema.optional().default({ addresses: [] }),
}).strict();

const heartbeatSchema = z.object({
  token: z.string(),
  inventory: deviceInventorySchema,
  network: networkAttestationSchema.optional().default({ addresses: [] }),
}).strict();

const createJobSchema = z.object({
  deviceId: z.string(),
  templateId: z.string(),
}).strict();

const llmConnectionSchema = z.object({
  provider: llmProviderSchema,
  baseUrl: z.string().url().max(500).optional(),
  apiKey: z.string().max(16_384).optional(),
}).strict();

const managedCredentialSchema = z.object({
  ref: z.string().regex(/^secret:\/\/credentials\/[0-9a-f-]{36}$/),
  label: z.string().min(1).max(120),
  kind: z.enum(["api_key", "environment"]),
  value: z.string().min(1).max(16_384),
}).strict();

const managedTemplateSchema = z.object({
  template: templateSchema,
  credentials: z.array(managedCredentialSchema).max(50),
}).strict();

const jobUpdateSchema = z.object({
  deviceToken: z.string(),
  status: z.enum(["succeeded", "failed"]).optional(),
  event: jobEventSchema,
}).strict();

const agentTokenSchema = z.object({ deviceToken: z.string() }).strict();
const credentialResolutionSchema = z.object({
  deviceToken: z.string(),
  refs: z.array(z.string().regex(/^secret:\/\//)).max(50),
}).strict();

app.setErrorHandler((error, _request, reply) => {
  if (error instanceof z.ZodError) {
    return reply.status(400).send({ error: "Invalid request", details: error.issues });
  }
  app.log.error(error);
  return reply.status(500).send({ error: "Internal server error" });
});

app.get("/api/health", async () => ({
  ok: true,
  storage: "sqlite",
  signing: "ed25519",
  credentialEncryption: "aes-256-gcm",
  operatorAuthentication: operatorToken ? "token" : "disabled",
  corporateNetworkConfigured: networkPolicy.corporateNetworks.length > 0,
  corporateProbeRequired: networkPolicy.requireProbe,
}));

app.get("/api/state", async () => ({
  devices: store.listDevices(),
  templates: store.listTemplates(),
  jobs: store.listJobs(),
  auditEvents: store.listAuditEvents(),
}));

app.post("/api/llm/models", async (request, reply) => {
  const input = llmConnectionSchema.parse(request.body);
  try {
    const result = await discoverLlmModels(input, { allowedHosts: llmAllowedHosts });
    return { ok: true, ...result };
  } catch (error) {
    if (error instanceof LlmConnectionError) {
      return reply.status(error.statusCode).send({ error: error.message });
    }
    throw error;
  }
});

app.post("/api/devices/enroll", async (request, reply) => {
  const input = enrollmentSchema.parse(request.body);
  if (!safeEqual(input.enrollmentToken, enrollmentToken)) {
    return reply.status(403).send({ error: "Enrollment token rejected" });
  }
  const deviceToken = randomBytes(32).toString("hex");
  const network = evaluateDeviceNetwork(input.network, request.ip, networkPolicy);
  const device = store.enrollDevice(input.name, input.inventory, network, deviceToken);
  return reply.status(201).send({
    deviceId: device.id,
    deviceToken,
    serverPublicKey: signing.publicKey,
  });
});

app.post("/api/devices/:deviceId/heartbeat", async (request, reply) => {
  const { deviceId } = request.params as { deviceId: string };
  const input = heartbeatSchema.parse(request.body);
  const network = evaluateDeviceNetwork(input.network, request.ip, networkPolicy);
  const device = store.heartbeat(deviceId, input.token, input.inventory, network);
  if (!device) return reply.status(401).send({ error: "Device authentication failed" });
  return { device };
});

app.post("/api/templates", async (request, reply) => {
  const template = templateSchema.parse(request.body);
  store.upsertTemplate(template, readActor(request));
  return reply.status(201).send({ template });
});

app.post("/api/templates/create", async (request, reply) => {
  const template = templateSchema.parse(request.body);
  const created = store.createTemplate(template, readActor(request));
  if (!created) return reply.status(409).send({ error: "Template ID already exists" });
  return reply.status(201).send({ template: created });
});

app.post("/api/templates/create-managed", async (request, reply) => {
  const input = managedTemplateSchema.parse(request.body);
  const expectedRefs = new Set(input.template.resources.flatMap((resource) => {
    if ((resource.type === "environment" || resource.type === "llm_config")
      && resource.credentialRef?.startsWith("secret://credentials/")) {
      return [resource.credentialRef];
    }
    return [];
  }));
  const suppliedRefs = new Set(input.credentials.map((credential) => credential.ref));
  if (expectedRefs.size !== input.credentials.length
    || suppliedRefs.size !== input.credentials.length
    || [...expectedRefs].some((ref) => !suppliedRefs.has(ref))) {
    return reply.status(400).send({ error: "托管凭证与模板资源不匹配。" });
  }

  const created = store.createTemplateWithCredentials(
    input.template,
    input.credentials.map(({ value, ...credential }) => ({
      ...credential,
      encryptedValue: credentialVault.encrypt(value),
    })),
    readActor(request),
  );
  if (!created) return reply.status(409).send({ error: "Template ID already exists" });
  return reply.status(201).send({ template: created });
});

app.delete("/api/templates/:templateId", async (request, reply) => {
  const { templateId } = request.params as { templateId: string };
  const deleted = store.deleteTemplate(templateId, readActor(request));
  if (!deleted) return reply.status(409).send({ error: "Template cannot be deleted" });
  return reply.status(204).send();
});

app.post("/api/jobs", async (request, reply) => {
  const input = createJobSchema.parse(request.body);
  const device = store.getDevice(input.deviceId);
  const template = store.getTemplate(input.templateId);
  if (!device) return reply.status(404).send({ error: "Device not found" });
  if (device.status !== "online") return reply.status(409).send({ error: "Device is offline" });
  if (!template) return reply.status(404).send({ error: "Template not found" });
  if (device.inventory.executionMode === "apply" && !operatorToken) {
    return reply.status(503).send({
      error: "真实执行已锁定：请先在服务器配置 ENVPILOT_OPERATOR_TOKEN。",
    });
  }
  const missingCredentialRefs = store.missingCredentialRefs(template);
  if (missingCredentialRefs.length > 0) {
    return reply.status(409).send({
      error: `模板有 ${missingCredentialRefs.length} 个凭证尚未绑定，请在模板创建器中重新填写后再运行。`,
    });
  }
  const job = store.createJob(input.deviceId, template, readActor(request));
  return reply.status(201).send({ job });
});

app.post("/api/jobs/:jobId/cancel", async (request, reply) => {
  const { jobId } = request.params as { jobId: string };
  const job = store.cancelJob(jobId, readActor(request));
  if (!job) return reply.status(409).send({ error: "Job is already terminal or missing" });
  return { job };
});

app.post("/api/jobs/:jobId/retry", async (request, reply) => {
  const { jobId } = request.params as { jobId: string };
  const job = store.retryJob(jobId, readActor(request));
  if (!job) return reply.status(409).send({ error: "Only failed, cancelled, or expired jobs can be retried" });
  return reply.status(201).send({ job });
});

app.post("/api/agent/:deviceId/jobs/claim", async (request, reply) => {
  const { deviceId } = request.params as { deviceId: string };
  const token = readBearerToken(request.headers.authorization);
  if (!token || !store.authenticate(deviceId, token)) {
    return reply.status(401).send({ error: "Device authentication failed" });
  }
  const job = store.claimNextJob(deviceId);
  if (!job) return reply.status(204).send();
  const payload = toPayload(job);
  return { payload, signature: signing.signPayload(payload) };
});

app.post("/api/agent/:deviceId/jobs/:jobId/lease", async (request, reply) => {
  const { deviceId, jobId } = request.params as { deviceId: string; jobId: string };
  const input = agentTokenSchema.parse(request.body);
  if (!store.authenticate(deviceId, input.deviceToken)) {
    return reply.status(401).send({ error: "Device authentication failed" });
  }
  const status = store.renewLease(jobId, deviceId);
  if (!status) return reply.status(404).send({ error: "Job not found" });
  return { status };
});

app.post("/api/agent/:deviceId/jobs/:jobId/credentials", async (request, reply) => {
  const { deviceId, jobId } = request.params as { deviceId: string; jobId: string };
  const input = credentialResolutionSchema.parse(request.body);
  if (!store.authenticate(deviceId, input.deviceToken)) {
    return reply.status(401).send({ error: "Device authentication failed" });
  }
  if (!isSecureCredentialRequest(request) && !allowInsecureCredentialTransport) {
    return reply.status(426).send({ error: "Credential delivery requires HTTPS or a loopback connection" });
  }
  const job = store.getJob(jobId);
  if (!job || job.deviceId !== deviceId || job.status !== "running") {
    return reply.status(409).send({ error: "Credentials are available only to the running target job" });
  }
  const allowedRefs = new Set(job.template.resources.flatMap((resource) => {
    if ((resource.type === "environment" || resource.type === "llm_config")
      && resource.credentialRef) {
      return [resource.credentialRef];
    }
    return [];
  }));
  const uniqueRefs = [...new Set(input.refs)];
  if (uniqueRefs.some((ref) => !allowedRefs.has(ref))) {
    return reply.status(403).send({ error: "Credential reference is not authorized for this job" });
  }
  const credentials = store.getJobCredentials(jobId, uniqueRefs);
  if (credentials.length !== uniqueRefs.length) {
    return reply.status(409).send({ error: "One or more job credentials are unavailable" });
  }
  return {
    credentials: credentials.map((credential) => ({
      ref: credential.ref,
      value: credentialVault.decrypt(credential.encryptedValue),
    })),
  };
});

app.post("/api/jobs/:jobId/events", async (request, reply) => {
  const { jobId } = request.params as { jobId: string };
  const input = jobUpdateSchema.parse(request.body);
  const job = store.getJob(jobId);
  if (!job || !store.authenticate(job.deviceId, input.deviceToken)) {
    return reply.status(401).send({ error: "Device authentication failed" });
  }
  if (input.event.jobId !== jobId) {
    return reply.status(400).send({ error: "Event job ID does not match route" });
  }
  const updated = store.addJobEvent(jobId, input.event, input.status);
  return { job: updated };
});

function toPayload(job: Job): JobPayload {
  return {
    id: job.id,
    deviceId: job.deviceId,
    template: job.template,
    requestedBy: job.requestedBy,
    attempt: job.attempt,
    ...(job.sourceJobId ? { sourceJobId: job.sourceJobId } : {}),
    createdAt: job.createdAt,
    expiresAt: job.expiresAt,
  };
}

function readActor(request: FastifyRequest): string {
  if (operatorToken) return operatorId;
  const header = request.headers["x-envpilot-actor"];
  const value = Array.isArray(header) ? header[0] : header;
  return value?.trim().slice(0, 120) || "dev-operator";
}

function readBearerToken(header?: string): string | null {
  return header?.startsWith("Bearer ") ? header.slice(7) : null;
}

function safeEqual(left: string, right: string): boolean {
  const leftBuffer = Buffer.from(left);
  const rightBuffer = Buffer.from(right);
  return leftBuffer.length === rightBuffer.length && timingSafeEqual(leftBuffer, rightBuffer);
}

function isSecureCredentialRequest(request: FastifyRequest): boolean {
  if (request.protocol === "https") return true;
  const address = request.ip.toLowerCase();
  return address === "127.0.0.1" || address === "::1" || address === "::ffff:127.0.0.1";
}

const shutdown = async () => {
  await app.close();
  store.close();
  process.exit(0);
};
process.once("SIGINT", () => void shutdown());
process.once("SIGTERM", () => void shutdown());

await app.listen({ port, host: "0.0.0.0" });
