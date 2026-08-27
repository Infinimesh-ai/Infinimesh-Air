import {
  CircleAlert,
  CheckCircle2,
  Download,
  FileJson,
  ListChecks,
  LoaderCircle,
  Play,
  Plus,
  ScanSearch,
  ShieldCheck,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { Fragment, useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import {
  canCaptureLocalTemplate,
  describeTemplateCapturePlatform,
  type DoctorReport,
} from "./doctor";
import {
  applyTemplate,
  captureTemplate,
  createTemplate,
  deleteTemplate,
  downloadTemplate,
  fetchTemplates,
  importTemplate,
  planTemplate,
  type CaptureTemplateRequest,
  type TemplateOrigin,
  type TemplateApplyPlan,
  type TemplateSummary,
} from "./templates";

const componentOptions = [
  ["claude", "Claude"],
  ["codex", "Codex"],
  ["cc_switch", "CC Switch"],
  ["happy", "Happy"],
  ["v2raya", "v2rayA"],
  ["openvpn", "OpenVPN"],
  ["ibus", "IBus"],
  ["rime", "雾凇拼音"],
  ["rustdesk", "RustDesk"],
] as const;

type EditorMode = "capture" | "create" | null;

const initialCapture = (): CaptureTemplateRequest => ({
  name: `本机环境 ${new Date().toLocaleDateString("zh-CN")}`,
  description: "从当前电脑检测并生成",
  include_git_identity: false,
  include_workspaces: true,
  include_network_policy: true,
});

type TemplatesViewProps = {
  report: DoctorReport | null;
  doctorLoading: boolean;
  onRefreshDoctor: () => Promise<void>;
};

export function TemplatesView({ report, doctorLoading, onRefreshDoctor }: TemplatesViewProps) {
  const [templates, setTemplates] = useState<TemplateSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [editor, setEditor] = useState<EditorMode>(null);
  const [capture, setCapture] = useState(initialCapture);
  const [createName, setCreateName] = useState("");
  const [createDescription, setCreateDescription] = useState("");
  const [createComponents, setCreateComponents] = useState<string[]>([]);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [applyPlan, setApplyPlan] = useState<TemplateApplyPlan | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const captureReady = canCaptureLocalTemplate(report);
  const checkingPlatform = doctorLoading && report === null;

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setTemplates(await fetchTemplates());
      setError("");
    } catch (cause) {
      setError(messageOf(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function submitCapture(event: FormEvent) {
    event.preventDefault();
    if (doctorLoading || !captureReady) {
      setError("本机系统尚未通过 Ubuntu 26.04 LTS x86_64 检查，未抓取任何配置。");
      return;
    }
    await runMutation(async () => {
      const created = await captureTemplate(capture);
      setNotice(`“${created.name}”已从本机配置生成。`);
      setCapture(initialCapture());
      setEditor(null);
    });
  }

  async function submitCreate(event: FormEvent) {
    event.preventDefault();
    await runMutation(async () => {
      const created = await createTemplate({
        name: createName,
        description: createDescription,
        components: createComponents,
      });
      setNotice(`“${created.name}”已创建。`);
      setCreateName("");
      setCreateDescription("");
      setCreateComponents([]);
      setEditor(null);
    });
  }

  async function onImport(file: File | undefined) {
    if (!file) return;
    if (file.size > 512 * 1024) {
      setError("模板文件超过 512 KiB，未导入任何内容。");
      return;
    }
    await runMutation(async () => {
      const imported = await importTemplate(await file.text());
      setNotice(`“${imported.name}”已导入并通过格式检查。`);
    });
    if (fileInput.current) fileInput.current.value = "";
  }

  async function onDelete(id: string) {
    await runMutation(async () => {
      await deleteTemplate(id);
      setConfirmDelete(null);
      setNotice("模板已删除。其他配置和凭据没有变化。");
    });
  }

  async function onDownload(id: string) {
    setBusy(true);
    setError("");
    try {
      await downloadTemplate(id);
      setNotice("模板已导出，文件不包含 API Key、Token 或私钥。");
    } catch (cause) {
      setError(messageOf(cause));
    } finally {
      setBusy(false);
    }
  }

  async function onPlanApply(id: string) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      setApplyPlan(await planTemplate(id));
      setConfirmDelete(null);
    } catch (cause) {
      setError(messageOf(cause));
    } finally {
      setBusy(false);
    }
  }

  async function onApply(id: string) {
    await runMutation(async () => {
      const result = await applyTemplate(id);
      setApplyPlan(null);
      const pending = result.awaiting_local_inputs.length
        ? ` 下一步需在本机完成：${result.awaiting_local_inputs.join("、")}。`
        : "";
      setNotice(`模板已应用并完成独立检查。${pending}`);
      void onRefreshDoctor();
    });
  }

  async function runMutation(operation: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await operation();
      await refresh();
    } catch (cause) {
      setError(messageOf(cause));
    } finally {
      setBusy(false);
    }
  }

  function openEditor(mode: Exclude<EditorMode, null>) {
    if (mode === "capture" && !captureReady) {
      setError("本机系统尚未通过 Ubuntu 26.04 LTS x86_64 检查，未抓取任何配置。");
      return;
    }
    setEditor((current) => current === mode ? null : mode);
    setError("");
    setNotice("");
  }

  return (
    <>
      <header className="page-header">
        <div>
          <h1>模板</h1>
          <p>创建、抓取、导入和导出可重复使用的本机环境配置</p>
        </div>
        <div className="page-actions">
          <input
            ref={fileInput}
            className="visually-hidden"
            type="file"
            accept=".airtemplate,.json,application/json"
            onChange={(event) => void onImport(event.target.files?.[0])}
          />
          <button className="secondary-button" type="button" onClick={() => fileInput.current?.click()} disabled={busy}>
            <Upload size={15} /> 导入
          </button>
          <button className="secondary-button" type="button" onClick={() => openEditor("create")} disabled={busy}>
            <Plus size={15} /> 新建
          </button>
        </div>
      </header>

      {error && (
        <div className="template-message error" role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button>
        </div>
      )}
      {notice && (
        <div className="template-message success" role="status">
          <CheckCircle2 size={16} />
          <span>{notice}</span>
          <button type="button" onClick={() => setNotice("")} aria-label="关闭提示"><X size={14} /></button>
        </div>
      )}

      <section
        className={`capture-band ${captureReady ? "ready" : checkingPlatform ? "checking" : "blocked"}`}
        aria-labelledby="capture-title"
      >
        <span className="capture-band-icon">
          {checkingPlatform
            ? <LoaderCircle size={21} className="spin" />
            : captureReady ? <ScanSearch size={21} /> : <CircleAlert size={21} />}
        </span>
        <div>
          <h2 id="capture-title">
            {checkingPlatform
              ? "正在确认本机系统"
              : captureReady ? "快速复制这台电脑的环境" : "当前设备不能抓取配置"}
          </h2>
          <p aria-live="polite">
            {checkingPlatform
              ? "Air 正在检查操作系统、版本和处理器架构。"
              : describeTemplateCapturePlatform(report)}
          </p>
        </div>
        {captureReady ? (
          <button className="primary-button" type="button" onClick={() => openEditor("capture")} disabled={busy || doctorLoading}>
            <ScanSearch size={16} /> 抓取本机配置
          </button>
        ) : (
          <button className="secondary-button" type="button" onClick={() => void onRefreshDoctor()} disabled={busy || doctorLoading}>
            {doctorLoading ? <LoaderCircle size={16} className="spin" /> : <ScanSearch size={16} />}
            {doctorLoading ? "正在检查" : "重新检查"}
          </button>
        )}
      </section>

      {editor === "capture" && (
        <form className="template-editor" onSubmit={(event) => void submitCapture(event)}>
          <EditorHeading title="抓取本机配置" detail="扫描结果在保存前按安全边界过滤" onClose={() => setEditor(null)} />
          <div className="template-fields two-up">
            <LabeledInput label="模板名称" value={capture.name} onChange={(value) => setCapture({ ...capture, name: value })} required />
            <LabeledInput label="说明" value={capture.description} onChange={(value) => setCapture({ ...capture, description: value })} />
          </div>
          <div className="capture-options">
            <CaptureOption label="已安装组件" detail="只记录组件名称和检测到的版本" checked disabled />
            <CaptureOption label="Workspace" detail="只记录用户目录下的相对路径" checked={capture.include_workspaces} onChange={(checked) => setCapture({ ...capture, include_workspaces: checked })} />
            <CaptureOption label="网络策略" detail="记录模式和直连规则，不读取 VPN 或订阅正文" checked={capture.include_network_policy} onChange={(checked) => setCapture({ ...capture, include_network_policy: checked })} />
            <CaptureOption label="Git 姓名和邮箱" detail="个人信息，仅在主动选择后写入模板" checked={capture.include_git_identity} onChange={(checked) => setCapture({ ...capture, include_git_identity: checked })} />
          </div>
          <TemplateSafety />
          <div className="editor-actions">
            <button className="secondary-button" type="button" onClick={() => setEditor(null)}>取消</button>
            <button className="primary-button" type="submit" disabled={busy || doctorLoading || !captureReady || capture.name.trim().length < 2}>
              {busy ? <LoaderCircle size={15} className="spin" /> : <ScanSearch size={15} />}
              开始抓取
            </button>
          </div>
        </form>
      )}

      {editor === "create" && (
        <form className="template-editor" onSubmit={(event) => void submitCreate(event)}>
          <EditorHeading title="创建空白模板" detail="选择要在另一台电脑上配置的组件" onClose={() => setEditor(null)} />
          <div className="template-fields two-up">
            <LabeledInput label="模板名称" value={createName} onChange={setCreateName} required placeholder="例如：开发环境" />
            <LabeledInput label="说明" value={createDescription} onChange={setCreateDescription} placeholder="这个模板适合什么场景" />
          </div>
          <fieldset className="component-picker">
            <legend>包含的组件</legend>
            {componentOptions.map(([id, label]) => (
              <label key={id}>
                <input
                  type="checkbox"
                  checked={createComponents.includes(id)}
                  onChange={(event) => setCreateComponents(event.target.checked
                    ? [...createComponents, id]
                    : createComponents.filter((value) => value !== id))}
                />
                <span>{label}</span>
              </label>
            ))}
          </fieldset>
          <TemplateSafety />
          <div className="editor-actions">
            <button className="secondary-button" type="button" onClick={() => setEditor(null)}>取消</button>
            <button className="primary-button" type="submit" disabled={busy || createName.trim().length < 2}>
              {busy ? <LoaderCircle size={15} className="spin" /> : <Plus size={15} />}
              创建模板
            </button>
          </div>
        </form>
      )}

      <section className="template-library" aria-labelledby="template-library-title">
        <div className="section-header">
          <h2 id="template-library-title">已保存模板</h2>
          <span>{loading ? "正在读取" : `${templates.length} 个模板`}</span>
        </div>
        <div className="template-table" role="table" aria-label="已保存模板">
          <div className="template-table-head" role="row">
            <span>模板</span><span>内容</span><span>更新时间</span><span>操作</span>
          </div>
          {loading && (
            <div className="template-loading"><LoaderCircle size={17} className="spin" /> 正在读取本机模板</div>
          )}
          {!loading && templates.length === 0 && (
            <div className="template-empty">
              <FileJson size={24} />
              <strong>还没有模板</strong>
              <span>抓取当前电脑，或创建一个空白模板。</span>
            </div>
          )}
          {templates.map((template) => (
            <Fragment key={template.id}>
            <div className="template-row" role="row">
              <div className="template-title-cell" role="cell">
                <FileJson size={18} />
                <span><strong>{template.name}</strong><small>{template.description || originLabel(template.origin)}</small></span>
              </div>
              <div className="template-content-cell" role="cell">
                <span>{template.component_count} 个组件</span>
                <span>{template.workspace_count} 个 Workspace</span>
                {template.includes_git_identity && <span>Git 身份</span>}
              </div>
              <time role="cell" dateTime={template.updated_at}>{formatTime(template.updated_at)}</time>
              <div className="template-row-actions" role="cell">
                {confirmDelete === template.id ? (
                  <span className="delete-confirm">
                    <button type="button" onClick={() => setConfirmDelete(null)}>取消</button>
                    <button className="danger" type="button" onClick={() => void onDelete(template.id)} disabled={busy}>删除</button>
                  </span>
                ) : (
                  <>
                    <button type="button" title="检查并应用" aria-label={`检查并应用 ${template.name}`} onClick={() => void onPlanApply(template.id)} disabled={busy}><Play size={15} /></button>
                    <button type="button" title="导出模板" aria-label={`导出 ${template.name}`} onClick={() => void onDownload(template.id)} disabled={busy}><Download size={15} /></button>
                    <button type="button" title="删除模板" aria-label={`删除 ${template.name}`} onClick={() => setConfirmDelete(template.id)} disabled={busy}><Trash2 size={15} /></button>
                  </>
                )}
              </div>
            </div>
            {applyPlan?.template_id === template.id && (
              <div className="template-apply-panel" role="region" aria-label={`${template.name} 应用计划`}>
                <div className="template-apply-heading">
                  <ListChecks size={18} />
                  <div>
                    <strong>应用“{template.name}”到本机</strong>
                    <span>{applyPlan.actions.length} 项变更 · 组件版本由当前签名兼容清单确定</span>
                  </div>
                  <button type="button" onClick={() => setApplyPlan(null)} aria-label="关闭应用计划"><X size={15} /></button>
                </div>
                <div className="template-apply-actions">
                  {applyPlan.actions.map((action, index) => (
                    <span key={`${action.kind}-${action.target}-${index}`}>
                      <small>{applyActionLabel(action.kind)}</small>
                      <strong>{action.target}</strong>
                      {action.requires_system_authorization && <em>需系统授权</em>}
                    </span>
                  ))}
                </div>
                {!applyPlan.platform_ready && (
                  <p className="template-apply-blocker"><CircleAlert size={15} /> 当前设备未通过 Ubuntu 26.04 LTS x86_64 检查。</p>
                )}
                {applyPlan.missing_required_inputs.length > 0 && (
                  <p className="template-apply-blocker"><CircleAlert size={15} /> 仍需填写：{applyPlan.missing_required_inputs.join("、")}</p>
                )}
                <div className="template-apply-footer">
                  <span>网络策略只会暂存，启用受保护网络仍需单独本机确认。</span>
                  <button className="secondary-button" type="button" onClick={() => setApplyPlan(null)}>取消</button>
                  <button className="primary-button" type="button" onClick={() => void onApply(template.id)} disabled={busy || !applyPlan.platform_ready || applyPlan.missing_required_inputs.length > 0}>
                    {busy ? <LoaderCircle size={15} className="spin" /> : <Play size={15} />}
                    应用到本机
                  </button>
                </div>
              </div>
            )}
            </Fragment>
          ))}
        </div>
      </section>
    </>
  );
}

function EditorHeading(props: { title: string; detail: string; onClose: () => void }) {
  return (
    <div className="template-editor-heading">
      <div><h2>{props.title}</h2><p>{props.detail}</p></div>
      <button type="button" onClick={props.onClose} aria-label="关闭编辑器"><X size={16} /></button>
    </div>
  );
}

function LabeledInput(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  required?: boolean;
  placeholder?: string;
}) {
  return (
    <label className="template-field">
      <span>{props.label}</span>
      <input value={props.value} onChange={(event) => props.onChange(event.target.value)} required={props.required} placeholder={props.placeholder} maxLength={props.label === "说明" ? 240 : 80} />
    </label>
  );
}

function CaptureOption(props: {
  label: string;
  detail: string;
  checked: boolean;
  disabled?: boolean;
  onChange?: (checked: boolean) => void;
}) {
  return (
    <label className="capture-option">
      <input type="checkbox" checked={props.checked} disabled={props.disabled} onChange={(event) => props.onChange?.(event.target.checked)} />
      <span><strong>{props.label}</strong><small>{props.detail}</small></span>
    </label>
  );
}

function TemplateSafety() {
  return (
    <div className="template-safety">
      <ShieldCheck size={16} />
      <span>模板不会包含 API Key、Token、SSH 私钥、VPN 密钥、代理订阅或 Workspace 文件。</span>
    </div>
  );
}

function originLabel(origin: TemplateOrigin) {
  return { blank: "空白创建", captured: "本机抓取", imported: "文件导入" }[origin];
}

function applyActionLabel(kind: TemplateApplyPlan["actions"][number]["kind"]) {
  return {
    component: "组件",
    git_configuration: "Git",
    workspace: "Workspace",
    network_policy: "网络策略",
  }[kind];
}

function formatTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? "未知"
    : date.toLocaleString("zh-CN", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });
}

function messageOf(cause: unknown) {
  return cause instanceof Error ? cause.message : "模板操作失败，请重试。";
}
