export type TemplateOrigin = "blank" | "captured" | "imported";

export type TemplateSummary = {
  id: string;
  name: string;
  description: string | null;
  revision: number;
  created_at: string;
  updated_at: string;
  origin: TemplateOrigin;
  component_count: number;
  workspace_count: number;
  includes_git_identity: boolean;
};

export type AirTemplate = {
  schema: number;
  id: string;
  name: string;
  description: string | null;
  revision: number;
  created_at: string;
  updated_at: string;
  target: string;
  origin: TemplateOrigin;
  components: Array<{ id: string; version: string | null }>;
  git: {
    user_name: string | null;
    user_email: string | null;
    default_branch: string | null;
  } | null;
  workspaces: Array<{ relative_path: string }>;
  network_policy: unknown | null;
  required_inputs: Array<{
    id: string;
    label: string;
    kind: "text" | "email" | "secret" | "directory";
    required: boolean;
  }>;
};

export type CreateTemplateRequest = {
  name: string;
  description: string;
  components: string[];
};

export type CaptureTemplateRequest = {
  name: string;
  description: string;
  include_git_identity: boolean;
  include_workspaces: boolean;
  include_network_policy: boolean;
};

export type TemplateApplyPlan = {
  schema: 1;
  template_id: string;
  template_name: string;
  target: string;
  platform_ready: boolean;
  actions: Array<{
    kind: "component" | "git_configuration" | "workspace" | "network_policy";
    target: string;
    requires_system_authorization: boolean;
  }>;
  missing_required_inputs: string[];
  version_resolution: string;
};

export type TemplateApplyReport = {
  schema: 1;
  template_id: string;
  template_revision: number;
  applied_at: number;
  verified_components: string[];
  configured_git_keys: string[];
  registered_workspaces: string[];
  network_policy_staged: boolean;
  awaiting_local_inputs: string[];
};

export async function fetchTemplates(signal?: AbortSignal): Promise<TemplateSummary[]> {
  const payload = await requestJson("/api/air/templates", { signal });
  if (!Array.isArray(payload) || !payload.every(isTemplateSummary)) {
    throw new Error("Air 返回了无法识别的模板列表。请升级本机组件后重试。");
  }
  return payload;
}

export async function fetchTemplate(id: string): Promise<AirTemplate> {
  const payload = await requestJson(`/api/air/templates/${encodeURIComponent(id)}`);
  if (!isAirTemplate(payload)) throw new Error("Air 返回了无法识别的模板内容。");
  return payload;
}

export async function createTemplate(input: CreateTemplateRequest): Promise<AirTemplate> {
  return templateMutation("/api/air/templates/create", input);
}

export async function captureTemplate(input: CaptureTemplateRequest): Promise<AirTemplate> {
  return templateMutation("/api/air/templates/capture", input);
}

export async function importTemplate(content: string): Promise<AirTemplate> {
  return templateMutation("/api/air/templates/import", { content });
}

export async function planTemplate(id: string): Promise<TemplateApplyPlan> {
  const payload = await requestJson(`/api/air/templates/${encodeURIComponent(id)}/plan`);
  if (!isTemplateApplyPlan(payload)) throw new Error("Air 返回了无法识别的模板应用计划。");
  return payload;
}

export async function applyTemplate(id: string): Promise<TemplateApplyReport> {
  const payload = await requestJson(`/api/air/templates/${encodeURIComponent(id)}/apply`, {
    method: "POST",
  });
  if (!isTemplateApplyReport(payload)) throw new Error("Air 返回了无法识别的模板应用结果。");
  return payload;
}

export async function deleteTemplate(id: string): Promise<void> {
  const response = await fetch(`/api/air/templates/${encodeURIComponent(id)}`, {
    method: "DELETE",
  });
  if (!response.ok) throw new Error(await responseError(response));
}

export async function downloadTemplate(id: string) {
  const template = await fetchTemplate(id);
  const blob = new Blob([`${JSON.stringify(template, null, 2)}\n`], {
    type: "application/vnd.infinimesh.air-template+json",
  });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${safeFilename(template.name)}.airtemplate`;
  link.click();
  URL.revokeObjectURL(url);
}

async function templateMutation(path: string, input: object): Promise<AirTemplate> {
  const payload = await requestJson(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  if (!isAirTemplate(payload)) throw new Error("Air 返回了无法识别的模板内容。");
  return payload;
}

async function requestJson(path: string, init?: RequestInit): Promise<unknown> {
  let response: Response;
  try {
    response = await fetch(path, { cache: "no-store", ...init });
  } catch {
    throw new Error("无法连接本机 Air 服务。请确认服务正在运行后重试。");
  }
  if (!response.ok) throw new Error(await responseError(response));
  return response.json().catch(() => null);
}

async function responseError(response: Response) {
  const payload: unknown = await response.json().catch(() => null);
  return isRecord(payload) && typeof payload.error === "string"
    ? payload.error
    : "本机模板操作失败，请重试。";
}

function isTemplateSummary(value: unknown): value is TemplateSummary {
  return isRecord(value)
    && typeof value.id === "string"
    && typeof value.name === "string"
    && (value.description === null || typeof value.description === "string")
    && typeof value.revision === "number"
    && typeof value.created_at === "string"
    && typeof value.updated_at === "string"
    && ["blank", "captured", "imported"].includes(String(value.origin))
    && typeof value.component_count === "number"
    && typeof value.workspace_count === "number"
    && typeof value.includes_git_identity === "boolean";
}

function isAirTemplate(value: unknown): value is AirTemplate {
  return isRecord(value)
    && value.schema === 1
    && typeof value.id === "string"
    && typeof value.name === "string"
    && (value.description === null || typeof value.description === "string")
    && typeof value.revision === "number"
    && typeof value.created_at === "string"
    && typeof value.updated_at === "string"
    && typeof value.target === "string"
    && ["blank", "captured", "imported"].includes(String(value.origin))
    && Array.isArray(value.components)
    && Array.isArray(value.workspaces)
    && Array.isArray(value.required_inputs);
}

function isTemplateApplyPlan(value: unknown): value is TemplateApplyPlan {
  return isRecord(value)
    && value.schema === 1
    && typeof value.template_id === "string"
    && typeof value.template_name === "string"
    && typeof value.target === "string"
    && typeof value.platform_ready === "boolean"
    && Array.isArray(value.actions)
    && value.actions.every((action) => isRecord(action)
      && typeof action.kind === "string"
      && typeof action.target === "string"
      && typeof action.requires_system_authorization === "boolean")
    && Array.isArray(value.missing_required_inputs)
    && value.missing_required_inputs.every((input) => typeof input === "string")
    && typeof value.version_resolution === "string";
}

function isTemplateApplyReport(value: unknown): value is TemplateApplyReport {
  return isRecord(value)
    && value.schema === 1
    && typeof value.template_id === "string"
    && typeof value.template_revision === "number"
    && typeof value.applied_at === "number"
    && Array.isArray(value.verified_components)
    && value.verified_components.every((item) => typeof item === "string")
    && Array.isArray(value.configured_git_keys)
    && value.configured_git_keys.every((item) => typeof item === "string")
    && Array.isArray(value.registered_workspaces)
    && value.registered_workspaces.every((item) => typeof item === "string")
    && typeof value.network_policy_staged === "boolean"
    && Array.isArray(value.awaiting_local_inputs)
    && value.awaiting_local_inputs.every((item) => typeof item === "string");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function safeFilename(value: string) {
  const normalized = value.trim().replace(/[^a-zA-Z0-9\u4e00-\u9fff._-]+/g, "-");
  return normalized || "infinimesh-air-template";
}
