import {
  deviceInventorySchema,
  deviceNetworkSchema,
  jobEventSchema,
  jobStatusSchema,
  templateSchema,
  type AuditEvent,
  type Device,
  type DeviceInventory,
  type DeviceNetwork,
  type EnvironmentTemplate,
  type Job,
  type JobEvent,
  type JobPayload,
  type JobStatus,
} from "@envpilot/protocol";
import { createHash, randomUUID, timingSafeEqual } from "node:crypto";
import { DatabaseSync } from "node:sqlite";

type ActorType = AuditEvent["actorType"];

export interface StoredCredential {
  ref: string;
  label: string;
  kind: "api_key" | "environment";
  encryptedValue: string;
}

interface DeviceRow {
  id: string;
  name: string;
  inventory_json: string;
  network_json: string;
  token_hash: string;
  registered_at: string;
  last_seen_at: string;
}

interface TemplateRow { template_json: string }

interface JobRow {
  id: string;
  device_id: string;
  template_json: string;
  requested_by: string;
  attempt: number;
  source_job_id: string | null;
  status: string;
  created_at: string;
  expires_at: string;
  claimed_at: string | null;
  lease_expires_at: string | null;
  completed_at: string | null;
}

interface EventRow {
  id: string;
  job_id: string;
  at: string;
  level: string;
  message: string;
  resource_index: number | null;
}

interface AuditRow {
  id: string;
  at: string;
  actor_type: string;
  actor_id: string;
  action: string;
  target_type: string;
  target_id: string;
  summary: string;
}

const starterTemplate: EnvironmentTemplate = {
  id: "frontend-starter",
  name: "Frontend Developer",
  version: 1,
  description: "Git identity, Node.js, VS Code tooling, and a secret reference.",
  resources: [
    { type: "package", name: "git", manager: "auto" },
    { type: "package", name: "node", version: "22", manager: "auto" },
    { type: "git_identity", name: "New Developer", email: "developer@company.example" },
    {
      type: "ssh_key",
      provider: "github",
      algorithm: "ed25519",
      account: "developer@company.example",
    },
    { type: "editor_extension", editor: "vscode", extension: "dbaeumer.vscode-eslint" },
    {
      type: "environment",
      name: "LLM_API_KEY",
      credentialRef: "secret://teams/frontend/llm",
      scope: "user",
    },
  ],
};

export class SqliteStore {
  private readonly db: DatabaseSync;

  constructor(filename: string) {
    this.db = new DatabaseSync(filename);
    this.db.exec("PRAGMA foreign_keys = ON");
    if (filename !== ":memory:") this.db.exec("PRAGMA journal_mode = WAL");
    this.migrate();
    this.seed();
  }

  close(): void {
    this.db.close();
  }

  enrollDevice(
    name: string,
    inventory: DeviceInventory,
    network: DeviceNetwork,
    rawToken: string,
  ): Device {
    const id = `device_${randomUUID()}`;
    const now = new Date().toISOString();
    this.db.prepare(`
      INSERT INTO devices (
        id, name, inventory_json, network_json, token_hash, registered_at, last_seen_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?)
    `).run(
      id,
      name,
      JSON.stringify(inventory),
      JSON.stringify(deviceNetworkSchema.parse(network)),
      hashToken(rawToken),
      now,
      now,
    );
    this.audit("system", "enrollment", "device.enrolled", "device", id, `${name} enrolled.`);
    return this.getDevice(id)!;
  }

  authenticate(deviceId: string, rawToken: string): boolean {
    const row = this.db.prepare("SELECT token_hash FROM devices WHERE id = ?")
      .get(deviceId) as { token_hash: string } | undefined;
    if (!row) return false;
    const expected = Buffer.from(row.token_hash, "hex");
    const actual = Buffer.from(hashToken(rawToken), "hex");
    return expected.length === actual.length && timingSafeEqual(expected, actual);
  }

  heartbeat(
    deviceId: string,
    rawToken: string,
    inventory: DeviceInventory,
    network: DeviceNetwork,
  ): Device | null {
    if (!this.authenticate(deviceId, rawToken)) return null;
    this.db.prepare(`
      UPDATE devices SET inventory_json = ?, network_json = ?, last_seen_at = ? WHERE id = ?
    `).run(
      JSON.stringify(inventory),
      JSON.stringify(deviceNetworkSchema.parse(network)),
      new Date().toISOString(),
      deviceId,
    );
    return this.getDevice(deviceId);
  }

  listDevices(): Device[] {
    return (this.db.prepare("SELECT * FROM devices ORDER BY registered_at DESC").all() as unknown as DeviceRow[])
      .map((row) => this.mapDevice(row));
  }

  getDevice(id: string): Device | null {
    const row = this.db.prepare("SELECT * FROM devices WHERE id = ?").get(id) as unknown as DeviceRow | undefined;
    return row ? this.mapDevice(row) : null;
  }

  createTemplate(template: EnvironmentTemplate, actorId: string): EnvironmentTemplate | null {
    const now = new Date().toISOString();
    const result = this.db.prepare(`
      INSERT OR IGNORE INTO templates (id, template_json, created_at, updated_at)
      VALUES (?, ?, ?, ?)
    `).run(template.id, JSON.stringify(template), now, now);
    if (result.changes === 0) return null;
    this.audit("operator", actorId, "template.created", "template", template.id, `${template.name} v${template.version} created.`);
    return template;
  }

  createTemplateWithCredentials(
    template: EnvironmentTemplate,
    credentials: StoredCredential[],
    actorId: string,
  ): EnvironmentTemplate | null {
    const now = new Date().toISOString();
    this.db.exec("BEGIN IMMEDIATE");
    try {
      const result = this.db.prepare(`
        INSERT OR IGNORE INTO templates (id, template_json, created_at, updated_at)
        VALUES (?, ?, ?, ?)
      `).run(template.id, JSON.stringify(template), now, now);
      if (result.changes === 0) {
        this.db.exec("ROLLBACK");
        return null;
      }
      const insertCredential = this.db.prepare(`
        INSERT INTO credentials (
          ref, template_id, label, kind, encrypted_value, created_at
        ) VALUES (?, ?, ?, ?, ?, ?)
      `);
      for (const credential of credentials) {
        insertCredential.run(
          credential.ref,
          template.id,
          credential.label,
          credential.kind,
          credential.encryptedValue,
          now,
        );
      }
      this.audit(
        "operator",
        actorId,
        "template.created",
        "template",
        template.id,
        `${template.name} v${template.version} created with ${credentials.length} managed credentials.`,
      );
      this.db.exec("COMMIT");
      return template;
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
  }

  countCredentials(templateId: string): number {
    const row = this.db.prepare(`
      SELECT COUNT(*) AS count FROM credentials WHERE template_id = ?
    `).get(templateId) as { count: number };
    return row.count;
  }

  missingCredentialRefs(template: EnvironmentTemplate): string[] {
    const refs = credentialRefs(template);
    const findCredential = this.db.prepare(`
      SELECT 1 FROM credentials WHERE template_id = ? AND ref = ?
    `);
    return refs.filter((ref) => !findCredential.get(template.id, ref));
  }

  getJobCredentials(jobId: string, refs: string[]): StoredCredential[] {
    const findCredential = this.db.prepare(`
      SELECT ref, label, kind, encrypted_value
      FROM job_credentials WHERE job_id = ? AND ref = ?
    `);
    return refs.flatMap((ref) => {
      const row = findCredential.get(jobId, ref) as {
        ref: string;
        label: string;
        kind: StoredCredential["kind"];
        encrypted_value: string;
      } | undefined;
      return row ? [{
        ref: row.ref,
        label: row.label,
        kind: row.kind,
        encryptedValue: row.encrypted_value,
      }] : [];
    });
  }

  upsertTemplate(template: EnvironmentTemplate, actorId: string): EnvironmentTemplate {
    const now = new Date().toISOString();
    this.db.exec("BEGIN IMMEDIATE");
    try {
      // Imported template references are portable slots, never authorization to reuse old secrets.
      this.db.prepare("DELETE FROM credentials WHERE template_id = ?").run(template.id);
      this.db.prepare(`
        INSERT INTO templates (id, template_json, created_at, updated_at)
        VALUES (?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET template_json = excluded.template_json, updated_at = excluded.updated_at
      `).run(template.id, JSON.stringify(template), now, now);
      this.db.exec("COMMIT");
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
    this.audit("operator", actorId, "template.imported", "template", template.id, `${template.name} v${template.version} imported.`);
    return template;
  }

  deleteTemplate(templateId: string, actorId: string): boolean {
    if (templateId === starterTemplate.id) return false;
    const result = this.db.prepare("DELETE FROM templates WHERE id = ?").run(templateId);
    if (result.changes === 0) return false;
    this.audit("operator", actorId, "template.deleted", "template", templateId, `${templateId} deleted.`);
    return true;
  }

  listTemplates(): EnvironmentTemplate[] {
    return (this.db.prepare("SELECT template_json FROM templates ORDER BY updated_at DESC").all() as unknown as TemplateRow[])
      .map((row) => templateSchema.parse(JSON.parse(row.template_json)));
  }

  getTemplate(id: string): EnvironmentTemplate | undefined {
    const row = this.db.prepare("SELECT template_json FROM templates WHERE id = ?").get(id) as unknown as TemplateRow | undefined;
    return row ? templateSchema.parse(JSON.parse(row.template_json)) : undefined;
  }

  createJob(
    deviceId: string,
    template: EnvironmentTemplate,
    requestedBy: string,
    options: { attempt?: number; sourceJobId?: string } = {},
  ): Job {
    const now = new Date();
    const payload: JobPayload = {
      id: `job_${randomUUID()}`,
      deviceId,
      template,
      requestedBy,
      attempt: options.attempt ?? 1,
      ...(options.sourceJobId ? { sourceJobId: options.sourceJobId } : {}),
      createdAt: now.toISOString(),
      expiresAt: new Date(now.getTime() + 10 * 60_000).toISOString(),
    };
    this.db.exec("BEGIN IMMEDIATE");
    try {
      this.db.prepare(`
        INSERT INTO jobs (
          id, device_id, template_json, requested_by, attempt, source_job_id,
          status, created_at, expires_at
        ) VALUES (?, ?, ?, ?, ?, ?, 'queued', ?, ?)
      `).run(
        payload.id,
        payload.deviceId,
        JSON.stringify(payload.template),
        payload.requestedBy,
        payload.attempt,
        payload.sourceJobId ?? null,
        payload.createdAt,
        payload.expiresAt,
      );

      const insertSnapshot = this.db.prepare(`
        INSERT INTO job_credentials (job_id, ref, label, kind, encrypted_value)
        VALUES (?, ?, ?, ?, ?)
      `);
      const findTemplateCredential = this.db.prepare(`
        SELECT ref, label, kind, encrypted_value
        FROM credentials WHERE template_id = ? AND ref = ?
      `);
      const findSourceCredential = this.db.prepare(`
        SELECT ref, label, kind, encrypted_value
        FROM job_credentials WHERE job_id = ? AND ref = ?
      `);
      for (const ref of credentialRefs(template)) {
        const row = (options.sourceJobId
          ? findSourceCredential.get(options.sourceJobId, ref)
          : findTemplateCredential.get(template.id, ref)) as {
            ref: string;
            label: string;
            kind: string;
            encrypted_value: string;
          } | undefined;
        if (row) {
          insertSnapshot.run(payload.id, row.ref, row.label, row.kind, row.encrypted_value);
        }
      }
      this.db.exec("COMMIT");
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
    this.audit("operator", requestedBy, "job.created", "job", payload.id, `Job created for ${template.name}.`);
    return this.getJob(payload.id)!;
  }

  claimNextJob(deviceId: string): Job | null {
    const now = new Date();
    const nowIso = now.toISOString();
    const leaseExpiresAt = new Date(now.getTime() + 15_000).toISOString();
    this.db.exec("BEGIN IMMEDIATE");
    try {
      this.db.prepare(`
        UPDATE jobs SET status = 'expired', completed_at = ?, lease_expires_at = NULL
        WHERE device_id = ? AND status = 'queued' AND expires_at <= ?
      `).run(nowIso, deviceId, nowIso);
      this.db.prepare(`
        UPDATE jobs SET status = 'queued', lease_expires_at = NULL
        WHERE device_id = ? AND status = 'running' AND lease_expires_at < ?
      `).run(deviceId, nowIso);
      const candidate = this.db.prepare(`
        SELECT id FROM jobs
        WHERE device_id = ? AND status = 'queued' AND expires_at > ?
        ORDER BY created_at ASC LIMIT 1
      `).get(deviceId, nowIso) as { id: string } | undefined;
      if (!candidate) {
        this.db.exec("COMMIT");
        return null;
      }
      const result = this.db.prepare(`
        UPDATE jobs
        SET status = 'running', claimed_at = COALESCE(claimed_at, ?), lease_expires_at = ?
        WHERE id = ? AND status = 'queued'
      `).run(nowIso, leaseExpiresAt, candidate.id);
      this.db.exec("COMMIT");
      if (result.changes === 0) return null;
      this.audit("device", deviceId, "job.claimed", "job", candidate.id, "Agent claimed the job.");
      return this.getJob(candidate.id);
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
  }

  renewLease(jobId: string, deviceId: string): JobStatus | null {
    const job = this.getJob(jobId);
    if (!job || job.deviceId !== deviceId) return null;
    if (job.status === "running") {
      this.db.prepare("UPDATE jobs SET lease_expires_at = ? WHERE id = ?")
        .run(new Date(Date.now() + 15_000).toISOString(), jobId);
    }
    return job.status;
  }

  cancelJob(jobId: string, actorId: string): Job | null {
    const now = new Date().toISOString();
    const result = this.db.prepare(`
      UPDATE jobs SET status = 'cancelled', completed_at = ?, lease_expires_at = NULL
      WHERE id = ? AND status IN ('queued', 'running')
    `).run(now, jobId);
    if (result.changes === 0) return null;
    this.audit("operator", actorId, "job.cancelled", "job", jobId, "Job cancelled by operator.");
    return this.getJob(jobId);
  }

  retryJob(jobId: string, actorId: string): Job | null {
    const source = this.getJob(jobId);
    if (!source || !["failed", "cancelled", "expired"].includes(source.status)) return null;
    const retry = this.createJob(source.deviceId, source.template, actorId, {
      attempt: source.attempt + 1,
      sourceJobId: source.id,
    });
    this.audit("operator", actorId, "job.retried", "job", retry.id, `Retry of ${source.id}.`);
    return retry;
  }

  addJobEvent(jobId: string, event: JobEvent, requestedStatus?: JobStatus): Job | null {
    const current = this.getJob(jobId);
    if (!current) return null;
    const parsedEvent = jobEventSchema.parse(event);
    this.db.prepare(`
      INSERT OR IGNORE INTO job_events (id, job_id, at, level, message, resource_index)
      VALUES (?, ?, ?, ?, ?, ?)
    `).run(
      parsedEvent.id,
      parsedEvent.jobId,
      parsedEvent.at,
      parsedEvent.level,
      parsedEvent.message,
      parsedEvent.resourceIndex ?? null,
    );

    if (requestedStatus && current.status === "running") {
      const nextStatus = jobStatusSchema.parse(requestedStatus);
      if (nextStatus === "succeeded" || nextStatus === "failed") {
        const completedAt = new Date().toISOString();
        this.db.prepare(`
          UPDATE jobs SET status = ?, completed_at = ?, lease_expires_at = NULL WHERE id = ?
        `).run(nextStatus, completedAt, jobId);
        this.audit("device", current.deviceId, "job.completed", "job", jobId, `Job ${nextStatus}.`);
      }
    }
    return this.getJob(jobId);
  }

  getJob(id: string): Job | null {
    const row = this.db.prepare("SELECT * FROM jobs WHERE id = ?").get(id) as unknown as JobRow | undefined;
    return row ? this.mapJob(row) : null;
  }

  listJobs(): Job[] {
    return (this.db.prepare("SELECT * FROM jobs ORDER BY created_at DESC").all() as unknown as JobRow[])
      .map((row) => this.mapJob(row));
  }

  listAuditEvents(limit = 100): AuditEvent[] {
    return (this.db.prepare("SELECT * FROM audit_events ORDER BY at DESC, rowid DESC LIMIT ?").all(limit) as unknown as AuditRow[])
      .map((row) => ({
        id: row.id,
        at: row.at,
        actorType: row.actor_type as AuditEvent["actorType"],
        actorId: row.actor_id,
        action: row.action as AuditEvent["action"],
        targetType: row.target_type as AuditEvent["targetType"],
        targetId: row.target_id,
        summary: row.summary,
      }));
  }

  private audit(
    actorType: ActorType,
    actorId: string,
    action: AuditEvent["action"],
    targetType: AuditEvent["targetType"],
    targetId: string,
    summary: string,
  ): void {
    this.db.prepare(`
      INSERT INTO audit_events (id, at, actor_type, actor_id, action, target_type, target_id, summary)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?)
    `).run(
      `audit_${randomUUID()}`,
      new Date().toISOString(),
      actorType,
      actorId,
      action,
      targetType,
      targetId,
      summary,
    );
  }

  private mapDevice(row: DeviceRow): Device {
    return {
      id: row.id,
      name: row.name,
      inventory: deviceInventorySchema.parse(JSON.parse(row.inventory_json)),
      network: deviceNetworkSchema.parse(JSON.parse(row.network_json)),
      status: Date.parse(row.last_seen_at) < Date.now() - 15_000 ? "offline" : "online",
      registeredAt: row.registered_at,
      lastSeenAt: row.last_seen_at,
    };
  }

  private mapJob(row: JobRow): Job {
    const eventRows = this.db.prepare("SELECT * FROM job_events WHERE job_id = ? ORDER BY at ASC, rowid ASC")
      .all(row.id) as unknown as EventRow[];
    return {
      id: row.id,
      deviceId: row.device_id,
      template: templateSchema.parse(JSON.parse(row.template_json)),
      requestedBy: row.requested_by,
      attempt: row.attempt,
      ...(row.source_job_id ? { sourceJobId: row.source_job_id } : {}),
      status: jobStatusSchema.parse(row.status),
      createdAt: row.created_at,
      expiresAt: row.expires_at,
      ...(row.claimed_at ? { claimedAt: row.claimed_at } : {}),
      ...(row.lease_expires_at ? { leaseExpiresAt: row.lease_expires_at } : {}),
      ...(row.completed_at ? { completedAt: row.completed_at } : {}),
      events: eventRows.map((event) => jobEventSchema.parse({
        id: event.id,
        jobId: event.job_id,
        at: event.at,
        level: event.level,
        message: event.message,
        ...(event.resource_index === null ? {} : { resourceIndex: event.resource_index }),
      })),
    };
  }

  private seed(): void {
    const row = this.db.prepare("SELECT COUNT(*) AS count FROM templates").get() as { count: number };
    if (row.count !== 0) return;
    const now = new Date().toISOString();
    this.db.prepare("INSERT INTO templates (id, template_json, created_at, updated_at) VALUES (?, ?, ?, ?)")
      .run(starterTemplate.id, JSON.stringify(starterTemplate), now, now);
  }

  private migrate(): void {
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS devices (
        id TEXT PRIMARY KEY, name TEXT NOT NULL, inventory_json TEXT NOT NULL,
        network_json TEXT NOT NULL DEFAULT '{"state":"unconfigured","checkedAt":"1970-01-01T00:00:00.000Z"}',
        token_hash TEXT NOT NULL, registered_at TEXT NOT NULL, last_seen_at TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS templates (
        id TEXT PRIMARY KEY, template_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS credentials (
        ref TEXT PRIMARY KEY,
        template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE CASCADE,
        label TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('api_key', 'environment')),
        encrypted_value TEXT NOT NULL,
        created_at TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS credentials_template ON credentials(template_id);
      CREATE TABLE IF NOT EXISTS jobs (
        id TEXT PRIMARY KEY, device_id TEXT NOT NULL REFERENCES devices(id), template_json TEXT NOT NULL,
        requested_by TEXT NOT NULL, attempt INTEGER NOT NULL, source_job_id TEXT, status TEXT NOT NULL,
        created_at TEXT NOT NULL, expires_at TEXT NOT NULL, claimed_at TEXT,
        lease_expires_at TEXT, completed_at TEXT
      );
      CREATE INDEX IF NOT EXISTS jobs_device_status ON jobs(device_id, status, created_at);
      CREATE TABLE IF NOT EXISTS job_credentials (
        job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
        ref TEXT NOT NULL, label TEXT NOT NULL, kind TEXT NOT NULL,
        encrypted_value TEXT NOT NULL,
        PRIMARY KEY (job_id, ref)
      );
      CREATE TABLE IF NOT EXISTS job_events (
        id TEXT PRIMARY KEY, job_id TEXT NOT NULL REFERENCES jobs(id), at TEXT NOT NULL,
        level TEXT NOT NULL, message TEXT NOT NULL, resource_index INTEGER
      );
      CREATE INDEX IF NOT EXISTS job_events_job ON job_events(job_id, at);
      CREATE TABLE IF NOT EXISTS audit_events (
        id TEXT PRIMARY KEY, at TEXT NOT NULL, actor_type TEXT NOT NULL, actor_id TEXT NOT NULL,
        action TEXT NOT NULL, target_type TEXT NOT NULL, target_id TEXT NOT NULL, summary TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS audit_events_time ON audit_events(at DESC);
    `);

    const deviceColumns = this.db.prepare("PRAGMA table_info(devices)").all() as unknown as Array<{ name: string }>;
    if (!deviceColumns.some((column) => column.name === "network_json")) {
      this.db.exec(`
        ALTER TABLE devices ADD COLUMN network_json TEXT NOT NULL
        DEFAULT '{"state":"unconfigured","checkedAt":"1970-01-01T00:00:00.000Z"}'
      `);
    }
  }
}

function credentialRefs(template: EnvironmentTemplate): string[] {
  return [...new Set(template.resources.flatMap((resource) => {
    if ((resource.type === "environment" || resource.type === "llm_config")
      && resource.credentialRef) {
      return [resource.credentialRef];
    }
    return [];
  }))];
}

function hashToken(token: string): string {
  return createHash("sha256").update(token).digest("hex");
}
