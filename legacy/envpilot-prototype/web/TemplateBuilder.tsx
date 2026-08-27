import {
  templateSchema,
  type EnvironmentTemplate,
  type LlmProvider,
  type Resource,
} from "@envpilot/protocol";
import {
  ArrowLeft,
  Bot,
  Braces,
  CheckCircle2,
  ChevronDown,
  CircleAlert,
  Code2,
  Eye,
  EyeOff,
  FileCode2,
  FolderGit2,
  GitBranch,
  KeyRound,
  LoaderCircle,
  LockKeyhole,
  Package,
  PlugZap,
  Plus,
  Save,
  ShieldCheck,
  Trash2,
  XCircle,
} from "lucide-react";
import { type FormEvent, useMemo, useState } from "react";

type PackageManager = "auto" | "brew" | "winget" | "apt" | "dnf";
type SecretScope = "user" | "project";
type TestState = "idle" | "testing" | "success" | "error";

interface PackageDraft {
  key: string;
  enabled: boolean;
  name: string;
  version: string;
  manager: PackageManager;
}

interface RepositoryDraft { key: string; url: string; directory: string; branch: string }
interface ExtensionDraft { key: string; extension: string }
interface SecretDraft { key: string; name: string; value: string; scope: SecretScope }

export interface ManagedTemplateSubmission {
  template: EnvironmentTemplate;
  credentials: Array<{
    ref: string;
    label: string;
    kind: "api_key" | "environment";
    value: string;
  }>;
}

const providerLabels: Record<LlmProvider, string> = {
  openai: "OpenAI",
  anthropic: "Anthropic",
  google: "Google Gemini",
  "openai-compatible": "OpenAI Compatible",
  ollama: "Ollama",
  "lm-studio": "LM Studio",
};

const providerBaseUrls: Record<LlmProvider, string> = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com/v1",
  google: "https://generativelanguage.googleapis.com/v1beta",
  "openai-compatible": "",
  ollama: "http://localhost:11434",
  "lm-studio": "http://localhost:1234/v1",
};

const initialPackages: PackageDraft[] = [
  { key: newKey(), enabled: true, name: "git", version: "", manager: "auto" },
  { key: newKey(), enabled: true, name: "node", version: "22", manager: "auto" },
  { key: newKey(), enabled: false, name: "python", version: "3.12", manager: "auto" },
  { key: newKey(), enabled: false, name: "docker", version: "", manager: "auto" },
];

export function TemplateBuilder({ existingIds, submitting, onCancel, onSave }: {
  existingIds: string[];
  submitting: boolean;
  onCancel(): void;
  onSave(submission: ManagedTemplateSubmission): Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [id, setId] = useState("");
  const [idTouched, setIdTouched] = useState(false);
  const [idSeed] = useState(() => newKey().slice(0, 8));
  const [description, setDescription] = useState("");
  const [version, setVersion] = useState(1);
  const [packages, setPackages] = useState(initialPackages);
  const [includeGit, setIncludeGit] = useState(true);
  const [gitName, setGitName] = useState("");
  const [gitEmail, setGitEmail] = useState("");
  const [includeSsh, setIncludeSsh] = useState(true);
  const [sshProvider, setSshProvider] = useState<"github" | "gitlab" | "internal">("github");
  const [repositories, setRepositories] = useState<RepositoryDraft[]>([]);
  const [extensions, setExtensions] = useState<ExtensionDraft[]>([]);
  const [includeLlm, setIncludeLlm] = useState(false);
  const [llmProvider, setLlmProvider] = useState<LlmProvider>("openai");
  const [llmBaseUrl, setLlmBaseUrl] = useState(providerBaseUrls.openai);
  const [llmApiKey, setLlmApiKey] = useState("");
  const [showApiKey, setShowApiKey] = useState(false);
  const [llmModel, setLlmModel] = useState("");
  const [llmModels, setLlmModels] = useState<string[]>([]);
  const [llmTestState, setLlmTestState] = useState<TestState>("idle");
  const [llmTestMessage, setLlmTestMessage] = useState("");
  const [llmCredentialId] = useState(newKey);
  const [secrets, setSecrets] = useState<SecretDraft[]>([]);
  const [validationError, setValidationError] = useState("");

  const resources = useMemo(() => compileResources({
    packages,
    includeGit,
    gitName,
    gitEmail,
    includeSsh,
    sshProvider,
    repositories,
    extensions,
    includeLlm,
    llmProvider,
    llmModel,
    llmBaseUrl,
    llmApiKey,
    llmCredentialId,
    secrets,
  }), [
    packages, includeGit, gitName, gitEmail, includeSsh, sshProvider, repositories,
    extensions, includeLlm, llmProvider, llmModel, llmBaseUrl, llmApiKey,
    llmCredentialId, secrets,
  ]);

  const credentials = useMemo(() => compileCredentials({
    includeLlm,
    llmProvider,
    llmApiKey,
    llmCredentialId,
    secrets,
  }), [includeLlm, llmProvider, llmApiKey, llmCredentialId, secrets]);

  function changeName(value: string) {
    setName(value);
    if (!idTouched) setId(slugify(value, idSeed));
  }

  function invalidateLlmTest() {
    setLlmTestState("idle");
    setLlmTestMessage("");
    setLlmModels([]);
    setLlmModel("");
  }

  function changeLlmProvider(provider: LlmProvider) {
    setLlmProvider(provider);
    setLlmBaseUrl(providerBaseUrls[provider]);
    setLlmApiKey("");
    invalidateLlmTest();
  }

  async function testLlmConnection() {
    setLlmTestState("testing");
    setLlmTestMessage("");
    try {
      const response = await fetch("/api/llm/models", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider: llmProvider,
          ...(llmBaseUrl.trim() ? { baseUrl: llmBaseUrl.trim() } : {}),
          ...(llmApiKey.trim() ? { apiKey: llmApiKey.trim() } : {}),
        }),
      });
      const body = await response.json().catch(() => ({})) as {
        error?: string;
        latencyMs?: number;
        models?: unknown;
      };
      if (!response.ok) throw new Error(body.error ?? `连接失败 (${response.status})`);
      if (!Array.isArray(body.models) || !body.models.every((model) => typeof model === "string")) {
        throw new Error("模型服务返回了无效列表");
      }
      setLlmModels(body.models);
      setLlmModel(body.models[0] ?? "");
      setLlmTestState("success");
      setLlmTestMessage(body.models.length > 0
        ? `连接成功 · ${body.models.length} 个模型 · ${body.latencyMs ?? 0} ms`
        : `连接成功 · 未返回模型 · ${body.latencyMs ?? 0} ms`);
    } catch (cause) {
      setLlmModels([]);
      setLlmTestState("error");
      setLlmTestMessage(cause instanceof Error ? cause.message : "连接失败");
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    setValidationError("");
    try {
      if (!name.trim()) throw new Error("请填写模板名称");
      let resolvedId = idTouched ? id : slugify(name, idSeed);
      if (!idTouched && existingIds.includes(resolvedId)) {
        resolvedId = `${resolvedId.slice(0, 54)}-${idSeed}`;
      }
      if (!/^[a-z0-9][a-z0-9-]{2,63}$/.test(resolvedId)) {
        throw new Error("模板 ID 需为 3-64 位小写字母、数字或连字符");
      }
      if (existingIds.includes(resolvedId)) throw new Error("模板 ID 已存在，请修改标识与版本中的模板 ID");
      if (includeLlm && !llmModel.trim()) throw new Error("请选择或填写默认模型");
      if (includeLlm && !isLocalProvider(llmProvider) && !llmApiKey.trim()) {
        throw new Error("请填写大模型 API Key");
      }
      setId(resolvedId);
      const template = templateSchema.parse({
        id: resolvedId,
        name: name.trim(),
        version,
        description: description.trim(),
        resources,
      });
      await onSave({ template, credentials });
    } catch (cause) {
      if (cause && typeof cause === "object" && "issues" in cause) {
        const issues = (cause as { issues: Array<{ message: string; path?: Array<string | number> }> }).issues;
        setValidationError(formatValidationIssue(issues[0]));
      } else {
        setValidationError(cause instanceof Error ? cause.message : "模板内容不完整");
      }
    }
  }

  const advancedCount = repositories.length + extensions.length + secrets.length;

  return (
    <form onSubmit={(event) => void submit(event)} className="builder-shell">
      <section className="page-header builder-header">
        <div><div className="eyebrow">模板创建器</div><h1>创建团队模板</h1><p>{resources.length} 项配置 · {credentials.length} 个托管凭证</p></div>
        <div className="builder-header-actions">
          <button type="button" className="secondary-button" onClick={onCancel}><ArrowLeft size={16} />返回</button>
          <button type="submit" className="primary-button" disabled={submitting || resources.length === 0}>{submitting ? <LoaderCircle size={16} className="spin" /> : <Save size={16} />}保存模板</button>
        </div>
      </section>

      {validationError && <div className="builder-error" role="alert" aria-live="polite"><CircleAlert size={17} />{validationError}</div>}

      <div className="builder-form simplified-builder">
        <BuilderSection number="01" title="基本信息" icon={<FileCode2 size={17} />}>
          <div className="form-grid two-columns">
            <Field label="模板名称"><input value={name} required maxLength={80} placeholder="研发环境" onChange={(event) => changeName(event.target.value)} /></Field>
            <Field label="说明"><input value={description} maxLength={240} placeholder="团队开发环境基线" onChange={(event) => setDescription(event.target.value)} /></Field>
          </div>
          <details className="inline-advanced">
            <summary>标识与版本 <ChevronDown size={14} /></summary>
            <div className="form-grid two-columns">
              <Field label="模板 ID"><input value={id} required pattern="[a-z0-9][a-z0-9-]{2,63}" onChange={(event) => { setIdTouched(true); setId(event.target.value.toLowerCase()); }} /></Field>
              <Field label="版本"><input type="number" min={1} value={version} onChange={(event) => setVersion(Number(event.target.value))} /></Field>
            </div>
          </details>
        </BuilderSection>

        <BuilderSection number="02" title="常用配置" icon={<Package size={17} />}>
          <Subheading icon={<Package size={15} />} title="软件工具" />
          <div className="quick-package-grid">
            {packages.map((item) => (
              <label className={`quick-package ${item.enabled ? "selected" : ""}`} key={item.key}>
                <input type="checkbox" checked={item.enabled} onChange={(event) => updateRow(setPackages, item.key, { enabled: event.target.checked })} />
                <span className="quick-check"><CheckCircle2 size={15} /></span>
                <strong>{packageLabel(item.name)}</strong>
                {item.version && <small>{item.version}</small>}
              </label>
            ))}
          </div>

          <div className="common-divider" />
          <Subheading icon={<GitBranch size={15} />} title="Git 与 SSH" action={<Toggle checked={includeGit} label="启用" onChange={setIncludeGit} compact />} />
          {includeGit && (
            <div className="nested-fields compact-nested">
              <div className="form-grid two-columns">
                <Field label="提交者名称"><input required value={gitName} placeholder="Zhang San" onChange={(event) => setGitName(event.target.value)} /></Field>
                <Field label="公司邮箱"><input required type="email" value={gitEmail} placeholder="name@company.com" onChange={(event) => setGitEmail(event.target.value)} /></Field>
              </div>
              <div className="ssh-inline">
                <Toggle checked={includeSsh} label="生成 SSH 密钥" onChange={setIncludeSsh} />
                {includeSsh && <select aria-label="代码托管平台" value={sshProvider} onChange={(event) => setSshProvider(event.target.value as typeof sshProvider)}><option value="github">GitHub</option><option value="gitlab">GitLab</option><option value="internal">内部 Git</option></select>}
              </div>
            </div>
          )}

          <div className="common-divider" />
          <Subheading icon={<Bot size={15} />} title="大模型" action={<Toggle checked={includeLlm} label="启用" onChange={setIncludeLlm} compact />} />
          {includeLlm && (
            <div className="llm-editor">
              <div className="form-grid two-columns">
                <Field label="供应商">
                  <select value={llmProvider} onChange={(event) => changeLlmProvider(event.target.value as LlmProvider)}>
                    {Object.entries(providerLabels).map(([value, label]) => <option value={value} key={value}>{label}</option>)}
                  </select>
                </Field>
                <Field label="接口 URL"><input required type="url" value={llmBaseUrl} placeholder="https://llm.company.com/v1" onChange={(event) => { setLlmBaseUrl(event.target.value); invalidateLlmTest(); }} /></Field>
              </div>
              {!isLocalProvider(llmProvider) && (
                <div className="builder-field">
                  <label htmlFor="llm-api-key">API Key</label>
                  <div className="secret-input-wrap">
                    <LockKeyhole size={15} />
                    <input id="llm-api-key" required type={showApiKey ? "text" : "password"} value={llmApiKey} autoComplete="off" placeholder="输入 API Key" onChange={(event) => { setLlmApiKey(event.target.value); invalidateLlmTest(); }} />
                    <button type="button" onClick={() => setShowApiKey((visible) => !visible)} title={showApiKey ? "隐藏 API Key" : "显示 API Key"} aria-label={showApiKey ? "隐藏 API Key" : "显示 API Key"}>{showApiKey ? <EyeOff size={15} /> : <Eye size={15} />}</button>
                  </div>
                </div>
              )}
              <div className="llm-test-row">
                <button type="button" className="secondary-button" disabled={llmTestState === "testing" || !llmBaseUrl.trim() || (!isLocalProvider(llmProvider) && !llmApiKey.trim())} onClick={() => void testLlmConnection()}>
                  {llmTestState === "testing" ? <LoaderCircle size={16} className="spin" /> : <PlugZap size={16} />}
                  {llmTestState === "testing" ? "正在连接" : "测试并获取模型"}
                </button>
                {llmTestMessage && <span className={`connection-result ${llmTestState}`}>{llmTestState === "success" ? <CheckCircle2 size={15} /> : <XCircle size={15} />}{llmTestMessage}</span>}
              </div>
              <Field label="默认模型">
                {llmModels.length > 0
                  ? <select required value={llmModel} onChange={(event) => setLlmModel(event.target.value)}>{llmModels.map((model) => <option value={model} key={model}>{model}</option>)}</select>
                  : <input required value={llmModel} placeholder="测试连接后选择，或手动填写" onChange={(event) => setLlmModel(event.target.value)} />}
              </Field>
            </div>
          )}
        </BuilderSection>

        <details className="advanced-config">
          <summary>
            <span className="advanced-summary-icon"><Braces size={17} /></span>
            <span><strong>高级配置</strong><small>{advancedCount > 0 ? `${advancedCount} 项` : "仓库、插件与环境密钥"}</small></span>
            <ChevronDown size={17} />
          </summary>
          <div className="advanced-config-body">
            <AdvancedGroup title="项目仓库" icon={<FolderGit2 size={15} />} action={<AddButton label="添加仓库" onClick={() => setRepositories((rows) => [...rows, { key: newKey(), url: "", directory: "~/work/", branch: "" }])} />}>
              <div className="editor-list">
                {repositories.map((item) => <div className="editor-row repository-editor" key={item.key}>
                  <input aria-label="仓库地址" value={item.url} placeholder="https://github.com/company/app.git" onChange={(event) => updateRow(setRepositories, item.key, { url: event.target.value })} />
                  <input aria-label="本地目录" value={item.directory} placeholder="~/work/app" onChange={(event) => updateRow(setRepositories, item.key, { directory: event.target.value })} />
                  <input aria-label="分支" value={item.branch} placeholder="默认分支" onChange={(event) => updateRow(setRepositories, item.key, { branch: event.target.value })} />
                  <RemoveButton label="删除仓库" onClick={() => setRepositories((rows) => rows.filter((row) => row.key !== item.key))} />
                </div>)}
                {repositories.length === 0 && <EmptyEditor label="未添加项目仓库" />}
              </div>
            </AdvancedGroup>

            <AdvancedGroup title="VS Code 插件" icon={<Code2 size={15} />} action={<AddButton label="添加插件" onClick={() => setExtensions((rows) => [...rows, { key: newKey(), extension: "" }])} />}>
              <div className="editor-list">
                {extensions.map((item) => <div className="editor-row extension-editor" key={item.key}><input aria-label="插件 ID" value={item.extension} placeholder="publisher.extension" onChange={(event) => updateRow(setExtensions, item.key, { extension: event.target.value })} /><RemoveButton label="删除插件" onClick={() => setExtensions((rows) => rows.filter((row) => row.key !== item.key))} /></div>)}
                {extensions.length === 0 && <EmptyEditor label="未添加 VS Code 插件" />}
              </div>
            </AdvancedGroup>

            <AdvancedGroup title="环境变量与密钥" icon={<KeyRound size={15} />} action={<AddButton label="添加密钥" onClick={() => setSecrets((rows) => [...rows, { key: newKey(), name: "", value: "", scope: "user" }])} />}>
              <div className="editor-list">
                {secrets.map((item) => <div className="editor-row secret-editor" key={item.key}>
                  <input aria-label="变量名称" value={item.name} placeholder="NPM_TOKEN" onChange={(event) => updateRow(setSecrets, item.key, { name: event.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, "") })} />
                  <input aria-label="密钥值" type="password" autoComplete="off" value={item.value} placeholder="输入密钥值" onChange={(event) => updateRow(setSecrets, item.key, { value: event.target.value })} />
                  <select aria-label="变量范围" value={item.scope} onChange={(event) => updateRow(setSecrets, item.key, { scope: event.target.value as SecretScope })}><option value="user">用户</option><option value="project">项目</option></select>
                  <RemoveButton label="删除密钥" onClick={() => setSecrets((rows) => rows.filter((row) => row.key !== item.key))} />
                </div>)}
                {secrets.length === 0 && <EmptyEditor label="未添加环境密钥" />}
              </div>
            </AdvancedGroup>
          </div>
        </details>

        <div className="builder-summary">
          <ShieldCheck size={17} />
          <span><strong>{resources.length} 项配置</strong><small>{credentials.length > 0 ? `${credentials.length} 个凭证将加密托管` : "不包含敏感凭证"}</small></span>
        </div>
      </div>
    </form>
  );
}

function compileResources(input: {
  packages: PackageDraft[];
  includeGit: boolean;
  gitName: string;
  gitEmail: string;
  includeSsh: boolean;
  sshProvider: "github" | "gitlab" | "internal";
  repositories: RepositoryDraft[];
  extensions: ExtensionDraft[];
  includeLlm: boolean;
  llmProvider: LlmProvider;
  llmModel: string;
  llmBaseUrl: string;
  llmApiKey: string;
  llmCredentialId: string;
  secrets: SecretDraft[];
}): Resource[] {
  const resources: Resource[] = input.packages
    .filter((item) => item.enabled && item.name.trim())
    .map((item) => ({ type: "package", name: item.name.trim(), manager: item.manager, ...(item.version.trim() ? { version: item.version.trim() } : {}) }));
  if (input.includeGit && input.gitName.trim() && input.gitEmail.trim()) resources.push({ type: "git_identity", name: input.gitName.trim(), email: input.gitEmail.trim() });
  if (input.includeGit && input.includeSsh && input.gitEmail.trim()) resources.push({ type: "ssh_key", provider: input.sshProvider, algorithm: "ed25519", account: input.gitEmail.trim() });
  for (const repository of input.repositories.filter((item) => item.url.trim() && item.directory.trim())) resources.push({ type: "repository", url: repository.url.trim(), directory: repository.directory.trim(), ...(repository.branch.trim() ? { branch: repository.branch.trim() } : {}) });
  for (const extension of input.extensions.filter((item) => item.extension.trim())) resources.push({ type: "editor_extension", editor: "vscode", extension: extension.extension.trim() });
  if (input.includeLlm && input.llmModel.trim()) resources.push({
    type: "llm_config",
    provider: input.llmProvider,
    model: input.llmModel.trim(),
    ...(input.llmBaseUrl.trim() ? { baseUrl: input.llmBaseUrl.trim() } : {}),
    ...(!isLocalProvider(input.llmProvider) && input.llmApiKey.trim()
      ? { credentialRef: managedCredentialRef(input.llmCredentialId) }
      : {}),
  });
  for (const secret of input.secrets.filter((item) => item.name && item.value)) resources.push({ type: "environment", name: secret.name, credentialRef: managedCredentialRef(secret.key), scope: secret.scope });
  return resources;
}

function compileCredentials(input: {
  includeLlm: boolean;
  llmProvider: LlmProvider;
  llmApiKey: string;
  llmCredentialId: string;
  secrets: SecretDraft[];
}): ManagedTemplateSubmission["credentials"] {
  const credentials: ManagedTemplateSubmission["credentials"] = [];
  if (input.includeLlm && !isLocalProvider(input.llmProvider) && input.llmApiKey.trim()) {
    credentials.push({
      ref: managedCredentialRef(input.llmCredentialId),
      label: `${providerLabels[input.llmProvider]} API Key`,
      kind: "api_key",
      value: input.llmApiKey.trim(),
    });
  }
  for (const secret of input.secrets.filter((item) => item.name && item.value)) {
    credentials.push({
      ref: managedCredentialRef(secret.key),
      label: secret.name,
      kind: "environment",
      value: secret.value,
    });
  }
  return credentials;
}

function BuilderSection({ number, title, icon, children }: { number: string; title: string; icon: React.ReactNode; children: React.ReactNode }) {
  return <section className="builder-section"><div className="builder-section-heading"><div><span>{number}</span><i>{icon}</i><h2>{title}</h2></div></div>{children}</section>;
}

function Subheading({ icon, title, action }: { icon: React.ReactNode; title: string; action?: React.ReactNode }) {
  return <div className="builder-subheading"><span>{icon}</span><strong>{title}</strong>{action && <div>{action}</div>}</div>;
}

function AdvancedGroup({ title, icon, action, children }: { title: string; icon: React.ReactNode; action: React.ReactNode; children: React.ReactNode }) {
  return <section className="advanced-group"><div className="advanced-group-heading"><div>{icon}<h3>{title}</h3></div>{action}</div>{children}</section>;
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return <label className="builder-field"><span>{label}</span>{children}</label>;
}

function Toggle({ checked, label, onChange, compact = false }: { checked: boolean; label: string; onChange(value: boolean): void; compact?: boolean }) {
  return <label className={`toggle-row ${compact ? "compact" : ""}`}><input type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} /><span className="toggle-track"><span /></span><strong>{label}</strong></label>;
}

function AddButton({ label, onClick }: { label: string; onClick(): void }) {
  return <button type="button" className="add-button" onClick={onClick}><Plus size={14} />{label}</button>;
}

function RemoveButton({ label, onClick }: { label: string; onClick(): void }) {
  return <button type="button" className="remove-button" title={label} aria-label={label} onClick={onClick}><Trash2 size={15} /></button>;
}

function EmptyEditor({ label }: { label: string }) {
  return <div className="empty-editor">{label}</div>;
}

function updateRow<T extends { key: string }>(setter: React.Dispatch<React.SetStateAction<T[]>>, key: string, patch: Partial<T>) {
  setter((rows) => rows.map((row) => row.key === key ? { ...row, ...patch } : row));
}

function slugify(value: string, seed: string): string {
  const slug = value.toLowerCase().trim().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 64);
  if (!slug) return `team-${seed}`;
  return slug.length < 3 ? `template-${slug}` : slug;
}

function formatValidationIssue(issue: { message: string; path?: Array<string | number> } | undefined): string {
  if (!issue) return "模板内容不完整";
  const path = issue.path ?? [];
  if (path[0] === "id") return "模板 ID 需为 3-64 位小写字母、数字或连字符";
  if (path[0] === "name") return "请填写模板名称";
  if (path.includes("email")) return "公司邮箱格式不正确";
  if (path.includes("url") || path.includes("baseUrl")) return "URL 格式不正确";
  if (path[0] === "resources") return "请检查配置项是否填写完整";
  return issue.message === "Invalid" ? "请检查表单中填写的内容" : issue.message;
}

function packageLabel(name: string): string {
  return name === "node" ? "Node.js" : name === "python" ? "Python" : `${name[0]?.toUpperCase() ?? ""}${name.slice(1)}`;
}

function managedCredentialRef(id: string): string {
  return `secret://credentials/${id}`;
}

function isLocalProvider(provider: LlmProvider): boolean {
  return provider === "ollama" || provider === "lm-studio";
}

function newKey(): string {
  return globalThis.crypto.randomUUID();
}
