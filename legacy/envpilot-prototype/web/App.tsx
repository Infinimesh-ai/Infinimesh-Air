import {
  controlStateSchema,
  describeResource,
  templateSchema,
  type AuditEvent,
  type ControlState,
  type Device,
  type EnvironmentTemplate,
  type Job,
  type Resource,
} from "@envpilot/protocol";
import {
  Braces,
  Check,
  CheckCircle2,
  ChevronRight,
  CircleAlert,
  CloudOff,
  Clock3,
  Code2,
  Bot,
  Download,
  FileJson,
  FolderGit2,
  GitBranch,
  HardDrive,
  History,
  KeyRound,
  Laptop,
  LayoutDashboard,
  ListRestart,
  LoaderCircle,
  LockKeyhole,
  LogIn,
  LogOut,
  Package,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  ScrollText,
  ServerCog,
  ShieldCheck,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { describeRequestFailure } from "./request-error";
import { TemplateBuilder } from "./TemplateBuilder";

type View = "configure" | "templates" | "create-template" | "jobs" | "audit";
type ConnectionStatus = "connecting" | "online" | "offline";
type Confirmation =
  | { kind: "delete-template" | "cancel-job"; id: string; label: string }
  | {
      kind: "start-job";
      deviceId: string;
      deviceName: string;
      templateId: string;
      templateName: string;
      mode: Device["inventory"]["executionMode"];
    };

const emptyState: ControlState = { devices: [], templates: [], jobs: [], auditEvents: [] };

export function App() {
  const [state, setState] = useState<ControlState>(emptyState);
  const [view, setView] = useState<View>("configure");
  const [deviceId, setDeviceId] = useState("");
  const [templateId, setTemplateId] = useState("");
  const [loading, setLoading] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus>("connecting");
  const [operatorToken, setOperatorToken] = useState(() => window.sessionStorage.getItem("envpilot.operatorToken") ?? "");
  const [authRequired, setAuthRequired] = useState(false);
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);

  async function refresh(token = operatorToken): Promise<boolean> {
    try {
      const response = await fetch("/api/state", { headers: authorizationHeaders(token) });
      setConnectionStatus("online");
      if (response.status === 401) {
        setAuthRequired(true);
        setError(token ? "操作员令牌无效" : "");
        return false;
      }
      if (!response.ok) throw new Error("控制服务器暂时不可用");
      const nextState = controlStateSchema.parse(await response.json());
      setState(nextState);
      setDeviceId((current) => nextState.devices.some((device) => device.id === current)
        ? current
        : nextState.devices[0]?.id ?? "");
      setTemplateId((current) => nextState.templates.some((template) => template.id === current)
        ? current
        : nextState.templates[0]?.id ?? "");
      setError("");
      setAuthRequired(false);
      return true;
    } catch (cause) {
      const failure = describeRequestFailure(cause, "状态加载失败");
      if (failure.kind === "connection") {
        setError("");
        setConnectionStatus("offline");
      } else {
        setError(failure.message);
      }
      return false;
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void refresh();
    const interval = window.setInterval(() => void refresh(), 5_000);
    return () => window.clearInterval(interval);
  }, [operatorToken]);

  const selectedDevice = state.devices.find((device) => device.id === deviceId);
  const selectedTemplate = state.templates.find((template) => template.id === templateId);
  const activeJob = useMemo(
    () => state.jobs.find((job) => job.deviceId === deviceId),
    [state.jobs, deviceId],
  );
  const runningJob = state.jobs.some(
    (job) => job.deviceId === deviceId && (job.status === "queued" || job.status === "running"),
  );

  async function mutate(path: string, options: RequestInit = {}): Promise<boolean> {
    setSubmitting(true);
    setError("");
    try {
      const response = await fetch(path, {
        ...options,
        headers: { ...authorizationHeaders(operatorToken), ...options.headers },
      });
      setConnectionStatus("online");
      if (response.status === 401) setAuthRequired(true);
      if (!response.ok) {
        const body = (await response.json().catch(() => ({}))) as { error?: string };
        throw new Error(body.error ?? `操作失败 (${response.status})`);
      }
      await refresh();
      return true;
    } catch (cause) {
      const failure = describeRequestFailure(cause, "操作失败");
      if (failure.kind === "connection") {
        setError("");
        setConnectionStatus("offline");
      } else {
        setError(failure.message);
      }
      return false;
    } finally {
      setSubmitting(false);
    }
  }

  async function startJob(deviceId: string, templateId: string) {
    await mutate("/api/jobs", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ deviceId, templateId }),
    });
  }

  async function importTemplate(file: File) {
    try {
      const parsed = templateSchema.parse(JSON.parse(await file.text()));
      const imported = await mutate("/api/templates", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(parsed),
      });
      if (imported) setTemplateId(parsed.id);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "模板导入失败");
    } finally {
      if (fileInput.current) fileInput.current.value = "";
    }
  }

  async function confirmAction() {
    if (!confirmation) return;
    if (confirmation.kind === "start-job") {
      await startJob(confirmation.deviceId, confirmation.templateId);
      setConfirmation(null);
      return;
    }
    const path = confirmation.kind === "delete-template"
      ? `/api/templates/${confirmation.id}`
      : `/api/jobs/${confirmation.id}/cancel`;
    await mutate(path, { method: confirmation.kind === "delete-template" ? "DELETE" : "POST" });
    setConfirmation(null);
  }

  async function authenticate(token: string) {
    const value = token.trim();
    if (!value) return;
    setLoading(true);
    if (await refresh(value)) {
      setOperatorToken(value);
      window.sessionStorage.setItem("envpilot.operatorToken", value);
    }
  }

  function retryConnection() {
    setLoading(true);
    setConnectionStatus("connecting");
    void refresh();
  }

  function logout() {
    window.sessionStorage.removeItem("envpilot.operatorToken");
    setOperatorToken("");
    setState(emptyState);
    setAuthRequired(true);
    setError("");
  }

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark"><ServerCog size={19} strokeWidth={2.2} /></span>
          <span>EnvPilot</span>
        </div>
        <div className="topbar-meta">
          <NetworkIndicator device={selectedDevice} loading={loading} connectionStatus={connectionStatus} />
          {operatorToken && !authRequired && (
            <button className="icon-button" onClick={logout} title="退出操作员会话" aria-label="退出操作员会话">
              <LogOut size={16} />
            </button>
          )}
          <button className="icon-button" disabled={loading} onClick={retryConnection} title="刷新状态" aria-label="刷新状态">
            <RefreshCw size={17} className={loading ? "spin" : ""} />
          </button>
        </div>
      </header>

      <aside className="sidebar">
        <nav className="view-nav" aria-label="控制台导航">
          <NavButton active={view === "configure"} icon={<LayoutDashboard size={16} />} label="设备配置" onClick={() => setView("configure")} />
          <NavButton active={view === "templates" || view === "create-template"} icon={<FileJson size={16} />} label="模板" count={state.templates.length} onClick={() => setView("templates")} />
          <NavButton active={view === "jobs"} icon={<History size={16} />} label="任务" count={state.jobs.length} onClick={() => setView("jobs")} />
          <NavButton active={view === "audit"} icon={<ScrollText size={16} />} label="审计" onClick={() => setView("audit")} />
        </nav>

        <div className="sidebar-divider" />
        <div className="sidebar-label">设备</div>
        <div className="device-list">
          {state.devices.map((device) => (
            <button
              className={`device-row ${device.id === deviceId ? "selected" : ""}`}
              key={device.id}
              onClick={() => { setDeviceId(device.id); setView("configure"); }}
            >
              <Laptop size={18} />
              <span className="device-copy">
                <strong>{device.name}</strong>
                <small>{platformName(device.inventory.platform)} · {device.inventory.architecture}</small>
              </span>
              <span className={`status-dot ${device.status}`} title={device.status === "online" ? "在线" : "离线"} />
            </button>
          ))}
          {!loading && state.devices.length === 0 && (
            <div className="empty-device"><HardDrive size={20} /><span>暂无已注册设备</span></div>
          )}
        </div>
        <div className="sidebar-footer"><ShieldCheck size={15} />Ed25519 任务验签</div>
      </aside>

      <main className="workspace">
        {connectionStatus === "offline" && <ConnectionBanner loading={loading} onRetry={retryConnection} />}
        {error && connectionStatus !== "offline" && <div className="error-banner"><CircleAlert size={17} />{error}<button onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
        {authRequired && <OperatorLogin submitting={loading || connectionStatus !== "online"} onSubmit={(token) => void authenticate(token)} />}
        {!authRequired && view === "configure" && connectionStatus === "offline" && !selectedDevice && (
          <section className="workspace-empty" aria-live="polite">
            <CloudOff size={28} />
            <h1>控制服务器未连接</h1>
            <p>恢复公司内网或安全隧道后，系统将自动重新连接。</p>
          </section>
        )}
        {!authRequired && view === "configure" && connectionStatus !== "offline" && loading && !selectedDevice && (
          <section className="workspace-empty" aria-live="polite">
            <LoaderCircle size={28} className="spin" />
            <h1>正在连接控制服务器</h1>
            <p>正在加载设备、模板与任务状态。</p>
          </section>
        )}
        {!authRequired && view === "configure" && (connectionStatus !== "offline" || selectedDevice) && (!loading || selectedDevice) && (
          <ConfigureView
            device={selectedDevice}
            template={selectedTemplate}
            templates={state.templates}
            activeJob={activeJob}
            templateId={templateId}
            running={runningJob}
            submitting={submitting}
            onTemplateChange={setTemplateId}
            onImport={() => fileInput.current?.click()}
            onStart={() => {
              if (!selectedDevice || !selectedTemplate) return;
              setConfirmation({
                kind: "start-job",
                deviceId: selectedDevice.id,
                deviceName: selectedDevice.name,
                templateId: selectedTemplate.id,
                templateName: selectedTemplate.name,
                mode: selectedDevice.inventory.executionMode,
              });
            }}
          />
        )}
        {!authRequired && view === "templates" && (
          <TemplatesView
            templates={state.templates}
            onCreate={() => setView("create-template")}
            onImport={() => fileInput.current?.click()}
            onExport={exportTemplate}
            onDelete={(template) => setConfirmation({ kind: "delete-template", id: template.id, label: template.name })}
          />
        )}
        {!authRequired && view === "create-template" && (
          <TemplateBuilder
            existingIds={state.templates.map((template) => template.id)}
            submitting={submitting}
            onCancel={() => setView("templates")}
            onSave={async (submission) => {
              const created = await mutate("/api/templates/create-managed", {
                method: "POST",
                headers: { "content-type": "application/json" },
                body: JSON.stringify(submission),
              });
              if (created) {
                setTemplateId(submission.template.id);
                setView("templates");
              }
              return created;
            }}
          />
        )}
        {!authRequired && view === "jobs" && (
          <JobsView
            jobs={state.jobs}
            devices={state.devices}
            submitting={submitting}
            onCancel={(job) => setConfirmation({ kind: "cancel-job", id: job.id, label: job.template.name })}
            onRetry={(job) => void mutate(`/api/jobs/${job.id}/retry`, { method: "POST" })}
          />
        )}
        {!authRequired && view === "audit" && <AuditView events={state.auditEvents} />}
      </main>

      <input
        ref={fileInput}
        type="file"
        accept="application/json,.json"
        hidden
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file) void importTemplate(file);
        }}
      />

      {confirmation && (
        <div className="modal-backdrop" role="presentation">
          <div className="confirm-dialog" role="dialog" aria-modal="true" aria-labelledby="confirm-title">
            <div className={`dialog-icon ${confirmation.kind === "start-job" ? "execution" : ""}`}>
              {confirmation.kind === "start-job" ? <Play size={20} fill="currentColor" /> : <CircleAlert size={20} />}
            </div>
            <h2 id="confirm-title">
              {confirmation.kind === "start-job"
                ? confirmation.mode === "apply" ? "执行真实配置" : "运行配置预演"
                : confirmation.kind === "delete-template" ? "删除模板" : "取消任务"}
            </h2>
            <p>{confirmation.kind === "start-job"
              ? `${confirmation.templateName} · ${confirmation.deviceName}${confirmation.mode === "apply" ? " · 将修改本机配置" : " · 不修改本机"}`
              : confirmation.label}</p>
            <div className="dialog-actions">
              <button className="secondary-button" onClick={() => setConfirmation(null)}>返回</button>
              <button className={confirmation.kind === "start-job" ? "primary-button" : "danger-button"} disabled={submitting} onClick={() => void confirmAction()}>
                {submitting
                  ? <LoaderCircle size={16} className="spin" />
                  : confirmation.kind === "start-job" ? <Play size={16} fill="currentColor" /> : confirmation.kind === "delete-template" ? <Trash2 size={16} /> : <X size={16} />}
                {confirmation.kind === "start-job" ? "确认执行" : "确认"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function ConnectionBanner({ loading, onRetry }: { loading: boolean; onRetry(): void }) {
  return (
    <section className="connection-banner" role="alert">
      <span className="connection-banner-icon"><CloudOff size={18} /></span>
      <span className="connection-banner-copy">
        <strong>控制服务器连接已中断</strong>
        <small>请检查公司内网或安全隧道，恢复后系统会自动重连。</small>
      </span>
      <button className="secondary-button" disabled={loading} onClick={onRetry}>
        <RefreshCw size={15} className={loading ? "spin" : ""} />重新连接
      </button>
    </section>
  );
}

function OperatorLogin({ submitting, onSubmit }: { submitting: boolean; onSubmit(token: string): void }) {
  const [token, setToken] = useState("");
  return (
    <form className="operator-login" onSubmit={(event) => { event.preventDefault(); onSubmit(token); }}>
      <span className="operator-login-icon"><LockKeyhole size={21} /></span>
      <div><div className="eyebrow">受控操作</div><h1>操作员登录</h1><p>真实配置任务需要服务器设置的操作员令牌。</p></div>
      <label className="operator-token-field">
        <span>操作员令牌</span>
        <input type="password" autoComplete="current-password" value={token} onChange={(event) => setToken(event.target.value)} autoFocus />
      </label>
      <button className="primary-button" type="submit" disabled={submitting || !token.trim()}>
        {submitting ? <LoaderCircle size={16} className="spin" /> : <LogIn size={16} />}登录
      </button>
    </form>
  );
}

function ConfigureView(props: {
  device?: Device;
  template?: EnvironmentTemplate;
  templates: EnvironmentTemplate[];
  activeJob?: Job;
  templateId: string;
  running: boolean;
  submitting: boolean;
  onTemplateChange(value: string): void;
  onImport(): void;
  onStart(): void;
}) {
  if (!props.device) {
    return <section className="workspace-empty"><HardDrive size={28} /><h1>等待设备上线</h1><p>控制台尚未收到 Agent 心跳。</p></section>;
  }
  return (
    <>
      <section className="device-header">
        <div><div className="eyebrow">当前设备</div><h1>{props.device.name}</h1><p>{platformName(props.device.inventory.platform)} {props.device.inventory.systemVersion ?? props.device.inventory.release} · Agent {props.device.inventory.agentVersion}</p></div>
        <StatusPill status={props.device.status} />
      </section>
      <div className="work-grid">
        <section className="configuration-panel">
          <SectionHeading index="01" title="配置模板" action={<button className="secondary-button" onClick={props.onImport}><Upload size={16} />导入模板</button>} />
          <label className="field-label" htmlFor="template">团队模板</label>
          <div className="select-wrap">
            <select id="template" value={props.templateId} onChange={(event) => props.onTemplateChange(event.target.value)}>
              {props.templates.map((template) => <option key={template.id} value={template.id}>{template.name} · v{template.version}</option>)}
            </select>
            <ChevronRight size={16} />
          </div>
          {props.template && <div className="template-summary"><p>{props.template.description}</p><span>{props.template.resources.length} 个受控资源</span></div>}

          <SectionHeading
            index="02"
            title="执行计划"
            className="plan-heading"
            action={<span className={`execution-mode-label ${props.device.inventory.executionMode}`}>
              {props.device.inventory.executionMode === "apply" ? "真实执行" : "仅预演"}
            </span>}
          />
          <ResourceList resources={props.template?.resources ?? []} />
          <div className="action-bar">
            <div className="safety-note"><ShieldCheck size={17} /><span>{props.device.inventory.executionMode === "apply" ? "将由本机 Agent 执行受控变更" : "当前 Agent 不会修改本机"} · Ed25519 验签</span></div>
            <button className="primary-button" disabled={!props.template || props.device.status !== "online" || props.running || props.submitting} onClick={props.onStart}>
              {props.submitting || props.running ? <LoaderCircle size={17} className="spin" /> : <Play size={17} fill="currentColor" />}
              {props.running ? "配置执行中" : props.device.inventory.executionMode === "apply" ? "执行配置" : "运行预演"}
            </button>
          </div>
        </section>
        <ActivityPanel job={props.activeJob} />
      </div>
    </>
  );
}

function TemplatesView({ templates, onCreate, onImport, onExport, onDelete }: {
  templates: EnvironmentTemplate[];
  onCreate(): void;
  onImport(): void;
  onExport(template: EnvironmentTemplate): void;
  onDelete(template: EnvironmentTemplate): void;
}) {
  return (
    <>
      <PageHeader
        eyebrow="配置资产"
        title="团队模板"
        detail={`${templates.length} 个版本化模板`}
        action={<div className="page-actions"><button className="secondary-button" onClick={onImport}><Upload size={16} />导入</button><button className="primary-button" onClick={onCreate}><Plus size={16} />创建模板</button></div>}
      />
      <div className="template-catalog">
        {templates.map((template) => (
          <article className="template-item" key={template.id}>
            <div className="template-item-head">
              <div><span className="template-version">v{template.version}</span><h2>{template.name}</h2><p>{template.description}</p></div>
              <div className="row-actions">
                <button className="icon-button-light" onClick={() => onExport(template)} title="导出模板" aria-label={`导出 ${template.name}`}><Download size={16} /></button>
                {template.id !== "frontend-starter" && <button className="icon-button-light danger" onClick={() => onDelete(template)} title="删除模板" aria-label={`删除 ${template.name}`}><Trash2 size={16} /></button>}
              </div>
            </div>
            <ResourceList resources={template.resources} compact />
          </article>
        ))}
      </div>
    </>
  );
}

function JobsView({ jobs, devices, submitting, onCancel, onRetry }: {
  jobs: Job[];
  devices: Device[];
  submitting: boolean;
  onCancel(job: Job): void;
  onRetry(job: Job): void;
}) {
  return (
    <>
      <PageHeader eyebrow="执行控制" title="任务历史" detail={`${jobs.length} 个持久化任务`} />
      <div className="data-table jobs-table">
        <div className="table-header"><span>任务</span><span>设备</span><span>状态</span><span>时间</span><span /></div>
        {jobs.map((job) => (
          <div className="table-row" key={job.id}>
            <div className="table-primary"><strong>{job.template.name}</strong><small>尝试 {job.attempt} · {job.id.slice(-8)}</small></div>
            <span>{devices.find((device) => device.id === job.deviceId)?.name ?? "未知设备"}</span>
            <JobStatus status={job.status} />
            <span>{formatDate(job.createdAt)}</span>
            <div className="row-actions">
              {(job.status === "queued" || job.status === "running") && <button className="text-action danger" disabled={submitting} onClick={() => onCancel(job)}><X size={14} />取消</button>}
              {(job.status === "failed" || job.status === "cancelled" || job.status === "expired") && <button className="text-action" disabled={submitting} onClick={() => onRetry(job)}><RotateCcw size={14} />重试</button>}
            </div>
          </div>
        ))}
        {jobs.length === 0 && <EmptyTable icon={<ListRestart size={22} />} label="暂无任务记录" />}
      </div>
    </>
  );
}

function AuditView({ events }: { events: AuditEvent[] }) {
  return (
    <>
      <PageHeader eyebrow="安全与合规" title="审计日志" detail={`${events.length} 条最近事件`} />
      <div className="audit-list">
        {events.map((event) => (
          <div className="audit-row" key={event.id}>
            <span className={`audit-actor ${event.actorType}`}>{event.actorType === "device" ? <Laptop size={15} /> : event.actorType === "operator" ? <Code2 size={15} /> : <ServerCog size={15} />}</span>
            <div><strong>{auditActionLabel(event.action)}</strong><p>{event.summary}</p><small>{event.actorId}</small></div>
            <time>{formatDate(event.at)}</time>
          </div>
        ))}
        {events.length === 0 && <EmptyTable icon={<ScrollText size={22} />} label="暂无审计事件" />}
      </div>
    </>
  );
}

function ActivityPanel({ job }: { job?: Job }) {
  return (
    <section className="activity-panel">
      <SectionHeading index="03" title="执行记录" action={job ? <JobStatus status={job.status} /> : undefined} />
      {job ? (
        <><div className="job-meta"><Code2 size={15} /><span>{job.template.name} · 尝试 {job.attempt}</span><small>{formatTime(job.createdAt)}</small></div>
          <div className="event-list">
            {job.events.map((event) => <div className={`event-row ${event.level}`} key={event.id}><span className="event-marker">{event.level === "success" ? <Check size={12} /> : event.level === "error" ? <CircleAlert size={12} /> : null}</span><div><p>{event.message}</p><time>{formatTime(event.at)}</time></div></div>)}
            {job.events.length === 0 && <div className="pending-event"><LoaderCircle size={16} className="spin" />等待 Agent 领取任务</div>}
          </div></>
      ) : <div className="empty-activity"><Clock3 size={22} /><p>此设备尚无配置记录</p></div>}
    </section>
  );
}

function ResourceList({ resources, compact = false }: { resources: Resource[]; compact?: boolean }) {
  return <div className={`resource-list ${compact ? "compact" : ""}`}>{resources.map((resource, index) => <div className="resource-row" key={`${resource.type}-${index}`}><span className="resource-icon">{resourceIcon(resource)}</span><span className="resource-copy"><strong>{describeResource(resource)}</strong><small>{resourceDetail(resource)}</small></span><Check size={16} className="allowed-icon" /></div>)}</div>;
}

function SectionHeading({ index, title, action, className = "" }: { index: string; title: string; action?: React.ReactNode; className?: string }) {
  return <div className={`section-heading ${className}`}><div><span className="section-index">{index}</span><h2>{title}</h2></div>{action}</div>;
}

function PageHeader({ eyebrow, title, detail, action }: { eyebrow: string; title: string; detail: string; action?: React.ReactNode }) {
  return <section className="page-header"><div><div className="eyebrow">{eyebrow}</div><h1>{title}</h1><p>{detail}</p></div>{action}</section>;
}

function NavButton({ active, icon, label, count, onClick }: { active: boolean; icon: React.ReactNode; label: string; count?: number; onClick(): void }) {
  return <button className={`nav-button ${active ? "active" : ""}`} onClick={onClick}>{icon}<span>{label}</span>{count !== undefined && <small>{count}</small>}</button>;
}

function EmptyTable({ icon, label }: { icon: React.ReactNode; label: string }) {
  return <div className="empty-table">{icon}<span>{label}</span></div>;
}

function StatusPill({ status }: { status: Device["status"] }) {
  return <span className={`status-pill ${status}`}><span />{status === "online" ? "在线" : "离线"}</span>;
}

function NetworkIndicator({ device, loading = false, connectionStatus }: {
  device?: Device;
  loading?: boolean;
  connectionStatus: ConnectionStatus;
}) {
  if (connectionStatus === "offline") {
    return (
      <span className="environment disconnected" title="浏览器当前无法连接 EnvPilot 控制服务器">
        <span />服务离线
      </span>
    );
  }

  if (loading && !device) {
    return (
      <span className="environment unknown" title="正在等待控制服务器返回设备网络状态">
        <span />正在检测
      </span>
    );
  }

  if (!device || device.status === "offline" || !device.network) {
    const title = !device
      ? "暂无在线设备，无法确认网络"
      : device.status === "offline"
        ? "Agent 已离线，无法确认当前网络"
        : "Agent 尚未上报网络证明";
    return (
      <span className="environment unknown" title={title}>
        <span />网络未知
      </span>
    );
  }

  const presentation = {
    trusted: {
      label: "公司内网",
      title: device.network.matchedCidr
        ? `服务端已验证公司网段 ${device.network.matchedCidr}`
        : "服务端已验证公司网络",
    },
    untrusted: {
      label: "非公司网络",
      title: "本机地址未匹配公司网段，或必需的内网探针未通过",
    },
    unconfigured: {
      label: "内网未配置",
      title: "管理员尚未配置 ENVPILOT_CORPORATE_CIDRS",
    },
  }[device.network.state];

  return (
    <span className={`environment ${device.network.state}`} title={presentation.title}>
      <span />{presentation.label}
    </span>
  );
}

function JobStatus({ status }: { status: Job["status"] }) {
  const labels: Record<Job["status"], string> = { queued: "排队中", running: "执行中", succeeded: "已完成", failed: "失败", cancelled: "已取消", expired: "已过期" };
  return <span className={`job-status ${status}`}>{status === "succeeded" ? <CheckCircle2 size={14} /> : status === "running" || status === "queued" ? <LoaderCircle size={14} className="spin" /> : <CircleAlert size={14} />}{labels[status]}</span>;
}

function exportTemplate(template: EnvironmentTemplate) {
  const blob = new Blob([`${JSON.stringify(template, null, 2)}\n`], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${template.id}-v${template.version}.json`;
  link.click();
  URL.revokeObjectURL(url);
}

function resourceIcon(resource: Resource) {
  switch (resource.type) {
    case "package": return <Package size={17} />;
    case "git_identity": return <GitBranch size={17} />;
    case "ssh_key": return <KeyRound size={17} />;
    case "editor_extension": return <Code2 size={17} />;
    case "environment": return <Braces size={17} />;
    case "repository": return <FolderGit2 size={17} />;
    case "llm_config": return <Bot size={17} />;
  }
}

function resourceDetail(resource: Resource): string {
  switch (resource.type) {
    case "package": return `${resource.manager} · ${resource.version ?? "团队默认版本"}`;
    case "git_identity": return resource.name;
    case "ssh_key": return `${resource.provider} · 不上传私钥`;
    case "editor_extension": return resource.editor;
    case "environment": return `${resource.scope === "user" ? "用户范围" : "项目范围"} · 凭证由服务端托管`;
    case "repository": return `${resource.directory}${resource.branch ? ` · ${resource.branch}` : ""}`;
    case "llm_config": return `${resource.baseUrl ?? "默认接口"}${resource.credentialRef ? " · 凭证由服务端托管" : " · 无需凭证"}`;
  }
}

function auditActionLabel(action: AuditEvent["action"]): string {
  const labels: Record<AuditEvent["action"], string> = {
    "device.enrolled": "设备注册",
    "template.created": "模板创建",
    "template.imported": "模板导入",
    "template.deleted": "模板删除",
    "job.created": "任务创建",
    "job.claimed": "任务领取",
    "job.cancelled": "任务取消",
    "job.retried": "任务重试",
    "job.completed": "任务完成",
  };
  return labels[action];
}

function platformName(platform: Device["inventory"]["platform"]): string {
  return platform === "darwin" ? "macOS" : platform === "win32" ? "Windows" : "Linux";
}

function authorizationHeaders(token: string): Record<string, string> {
  return token ? { authorization: `Bearer ${token}` } : {};
}

function formatTime(value: string): string {
  return new Intl.DateTimeFormat("zh-CN", { hour: "2-digit", minute: "2-digit", second: "2-digit" }).format(new Date(value));
}

function formatDate(value: string): string {
  return new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }).format(new Date(value));
}
