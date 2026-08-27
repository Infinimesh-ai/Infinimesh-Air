import { z } from "zod";

const packageResourceSchema = z.object({
  type: z.literal("package"),
  name: z.string().min(1),
  version: z.string().min(1).optional(),
  manager: z.enum(["auto", "brew", "winget", "apt", "dnf"]).default("auto"),
}).strict();

const gitIdentityResourceSchema = z.object({
  type: z.literal("git_identity"),
  name: z.string().min(1),
  email: z.string().email(),
}).strict();

const sshKeyResourceSchema = z.object({
  type: z.literal("ssh_key"),
  provider: z.enum(["github", "gitlab", "internal"]),
  algorithm: z.literal("ed25519").default("ed25519"),
  account: z.string().min(1),
}).strict();

const editorExtensionResourceSchema = z.object({
  type: z.literal("editor_extension"),
  editor: z.literal("vscode"),
  extension: z.string().min(1),
}).strict();

const environmentResourceSchema = z.object({
  type: z.literal("environment"),
  name: z.string().regex(/^[A-Z_][A-Z0-9_]*$/),
  credentialRef: z.string().regex(/^secret:\/\//),
  scope: z.enum(["user", "project"]).default("user"),
}).strict();

const repositoryResourceSchema = z.object({
  type: z.literal("repository"),
  url: z.string().regex(/^(https:\/\/|ssh:\/\/|git@)[^\s]+$/),
  directory: z.string().min(1).max(240).refine((value) => !value.split(/[\\/]/).includes(".."), {
    message: "Repository directory cannot contain parent traversal",
  }),
  branch: z.string().min(1).max(120).optional(),
}).strict();

export const llmProviderSchema = z.enum([
  "openai",
  "anthropic",
  "google",
  "openai-compatible",
  "ollama",
  "lm-studio",
]);

const llmConfigResourceSchema = z.object({
  type: z.literal("llm_config"),
  provider: llmProviderSchema,
  model: z.string().min(1).max(160),
  baseUrl: z.string().url().optional(),
  credentialRef: z.string().regex(/^secret:\/\//).optional(),
}).strict();

export const resourceSchema = z.discriminatedUnion("type", [
  packageResourceSchema,
  gitIdentityResourceSchema,
  sshKeyResourceSchema,
  editorExtensionResourceSchema,
  environmentResourceSchema,
  repositoryResourceSchema,
  llmConfigResourceSchema,
]);

export const templateSchema = z.object({
  id: z.string().regex(/^[a-z0-9][a-z0-9-]{2,63}$/),
  name: z.string().trim().min(1).max(80),
  version: z.number().int().positive(),
  description: z.string().max(240).default(""),
  resources: z.array(resourceSchema).min(1).max(100),
}).strict();

export const deviceInventorySchema = z.object({
  platform: z.enum(["darwin", "win32", "linux"]),
  architecture: z.string().min(1),
  release: z.string().min(1),
  systemVersion: z.string().min(1).optional(),
  username: z.string().min(1).optional(),
  packageManagers: z.array(z.enum(["brew", "winget", "apt", "dnf"])).max(4).default([]),
  executionMode: z.enum(["plan", "apply"]).default("plan"),
  hostname: z.string().min(1),
  agentVersion: z.string().min(1),
}).strict();

export const networkAttestationSchema = z.object({
  addresses: z.array(z.string().ip()).max(64),
  probeSucceeded: z.boolean().optional(),
}).strict();

export const deviceNetworkSchema = z.object({
  state: z.enum(["trusted", "untrusted", "unconfigured"]),
  checkedAt: z.string().datetime(),
  matchedCidr: z.string().min(1).optional(),
}).strict();

export const deviceSchema = z.object({
  id: z.string(),
  name: z.string(),
  status: z.enum(["online", "offline"]),
  registeredAt: z.string().datetime(),
  lastSeenAt: z.string().datetime(),
  inventory: deviceInventorySchema,
  network: deviceNetworkSchema,
}).strict();

export const jobStatusSchema = z.enum([
  "queued",
  "running",
  "succeeded",
  "failed",
  "cancelled",
  "expired",
]);

export const jobEventSchema = z.object({
  id: z.string(),
  jobId: z.string(),
  at: z.string().datetime(),
  level: z.enum(["info", "success", "error"]),
  message: z.string().min(1).max(500),
  resourceIndex: z.number().int().nonnegative().optional(),
});

export const jobPayloadSchema = z.object({
  id: z.string(),
  deviceId: z.string(),
  template: templateSchema,
  requestedBy: z.string().min(1).max(120),
  attempt: z.number().int().positive(),
  sourceJobId: z.string().optional(),
  createdAt: z.string().datetime(),
  expiresAt: z.string().datetime(),
}).strict();

export const signedJobSchema = z.object({
  payload: jobPayloadSchema,
  signature: z.string().min(40),
}).strict();

export const jobSchema = jobPayloadSchema.extend({
  status: jobStatusSchema,
  claimedAt: z.string().datetime().optional(),
  leaseExpiresAt: z.string().datetime().optional(),
  completedAt: z.string().datetime().optional(),
  events: z.array(jobEventSchema),
});

export const auditEventSchema = z.object({
  id: z.string(),
  at: z.string().datetime(),
  actorType: z.enum(["operator", "device", "system"]),
  actorId: z.string().min(1).max(120),
  action: z.enum([
    "device.enrolled",
    "template.created",
    "template.imported",
    "template.deleted",
    "job.created",
    "job.claimed",
    "job.cancelled",
    "job.retried",
    "job.completed",
  ]),
  targetType: z.enum(["device", "template", "job"]),
  targetId: z.string(),
  summary: z.string().min(1).max(240),
}).strict();

export const controlStateSchema = z.object({
  devices: z.array(deviceSchema),
  templates: z.array(templateSchema),
  jobs: z.array(jobSchema),
  auditEvents: z.array(auditEventSchema),
}).strict();

export type Resource = z.infer<typeof resourceSchema>;
export type EnvironmentTemplate = z.infer<typeof templateSchema>;
export type DeviceInventory = z.infer<typeof deviceInventorySchema>;
export type NetworkAttestation = z.infer<typeof networkAttestationSchema>;
export type DeviceNetwork = z.infer<typeof deviceNetworkSchema>;
export type LlmProvider = z.infer<typeof llmProviderSchema>;
export type Device = z.infer<typeof deviceSchema>;
export type JobStatus = z.infer<typeof jobStatusSchema>;
export type JobEvent = z.infer<typeof jobEventSchema>;
export type JobPayload = z.infer<typeof jobPayloadSchema>;
export type SignedJob = z.infer<typeof signedJobSchema>;
export type Job = z.infer<typeof jobSchema>;
export type AuditEvent = z.infer<typeof auditEventSchema>;
export type ControlState = z.infer<typeof controlStateSchema>;

export function stableStringify(value: unknown): string {
  if (Array.isArray(value)) {
    return `[${value.map(stableStringify).join(",")}]`;
  }
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>)
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([key, child]) => `${JSON.stringify(key)}:${stableStringify(child)}`);
    return `{${entries.join(",")}}`;
  }
  return JSON.stringify(value);
}

export function describeResource(resource: Resource): string {
  switch (resource.type) {
    case "package":
      return `Install ${resource.name}${resource.version ? ` ${resource.version}` : ""}`;
    case "git_identity":
      return `Configure Git identity for ${resource.email}`;
    case "ssh_key":
      return `Ensure an ${resource.algorithm} key for ${resource.provider}`;
    case "editor_extension":
      return `Install ${resource.extension} in VS Code`;
    case "environment":
      return `Resolve ${resource.name} from the company secret store`;
    case "repository":
      return `Checkout ${resource.url}`;
    case "llm_config":
      return `Configure ${resource.provider} model ${resource.model}`;
  }
}
