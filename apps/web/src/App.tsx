import {
  Activity,
  AppWindow,
  Bot,
  Check,
  CheckCircle2,
  ChevronRight,
  CircleAlert,
  CircleDashed,
  ClipboardCheck,
  Cloud,
  CloudOff,
  Download,
  Eye,
  EyeOff,
  ExternalLink,
  FileUp,
  FolderKanban,
  FolderOpen,
  FolderPlus,
  Gauge,
  HardDrive,
  Keyboard,
  KeyRound,
  LifeBuoy,
  LoaderCircle,
  LockKeyhole,
  Network,
  PackageCheck,
  Play,
  Power,
  RefreshCw,
  Route,
  Save,
  ServerCog,
  ShieldCheck,
  Terminal,
  TriangleAlert,
  Unlink,
  Wind,
  Wrench,
  X,
  Files,
  type LucideIcon,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  describeDoctorCheck,
  fetchDoctor,
  type DoctorCheck,
  type DoctorLevel,
  type DoctorReport,
} from "./doctor";
import { TemplatesView } from "./TemplatesView";
import {
  fetchInstallStatus,
  retryAutomaticInstall,
  type AutomaticInstallStatus,
} from "./install";
import {
  configureClaude,
  configureCodex,
  fetchClaudeConfiguration,
  fetchCodexConfiguration,
  openCcSwitch,
  startProviderLogin,
  testProvider,
  type ClaudeAuthMethod,
  type ClaudeConfigurationStatus,
  type ClaudePermissions,
  type CodexAuthMethod,
  type CodexConfigurationStatus,
  type CodexPermissions,
  type ProviderConfigurationState,
  type ProviderId,
} from "./provider";
import { fetchInputStatus, repairInput, type InputStatus } from "./input";
import {
  addWorkspace,
  createWorkspace,
  fetchWorkspaces,
  removeWorkspace,
  type WorkspaceEntry,
} from "./workspaces";
import { fetchSupportStatus, setSupportActive, type SupportStatus } from "./support";
import { deactivateNetwork, fetchNetworkStatus, importOpenVpn, type NetworkStatus } from "./network";

type View = "overview" | "setup" | "provider" | "templates" | "workspaces" | "network" | "input" | "support" | "diagnostics";

const navigation: Array<{ id: View; label: string; icon: LucideIcon }> = [
  { id: "overview", label: "节点概览", icon: Gauge },
  { id: "setup", label: "自动配置", icon: PackageCheck },
  { id: "provider", label: "模型与 Agent", icon: Bot },
  { id: "templates", label: "模板", icon: Files },
  { id: "workspaces", label: "Workspace", icon: FolderKanban },
  { id: "network", label: "受保护网络", icon: Network },
  { id: "input", label: "中文输入", icon: Keyboard },
  { id: "support", label: "远程支持", icon: LifeBuoy },
  { id: "diagnostics", label: "诊断", icon: Activity },
];

const installationSteps = [
  "环境预检",
  "信任根",
  "Ubuntu 软件包",
  "Air 组件",
  "Claude / Codex / CC Switch",
  "OpenVPN / v2rayA",
  "IBus / 雾凇拼音",
  "RustDesk",
  "设备与用户服务",
  "设备身份与配对",
  "独立验证",
];

const checkLabels: Record<string, string> = {
  "preflight.operatingsystem": "Ubuntu 系统",
  "preflight.operatingsystemversion": "系统版本",
  "preflight.architecture": "处理器架构",
  "preflight.desktop": "GNOME 桌面",
  "preflight.systemdusersession": "systemd 用户会话",
  "preflight.rootdisk": "根分区空间",
  "preflight.systemtime": "系统时间",
  "preflight.memory": "内存",
  "preflight.displaysession": "Wayland 会话",
  "preflight.secureboot": "Secure Boot",
  "preflight.existingcomponents": "已有组件",
  "component.claude": "Claude Code",
  "component.codex": "Codex CLI",
  "component.cc_switch": "CC Switch",
  "component.happy": "Happy Infinimesh",
  "component.v2raya": "v2rayA",
  "component.openvpn": "OpenVPN",
  "component.ibus": "IBus",
  "component.rime": "雾凇拼音",
  "component.rustdesk": "RustDesk",
  "service.air_sysd.transport": "air-sysd D-Bus",
  "service.air_sysd.mutations": "系统修改后端",
  "service.air_sysd.ubuntu_packages": "Ubuntu 软件包安装器",
  "service.air_sysd.system_services": "Air 系统服务控制器",
  "service.air_sysd.components": "第三方组件安装器",
  "service.air_sysd.manifest": "签名兼容清单",
  "service.air_sysd.network": "受保护网络后端",
  "component.ubuntu_packages": "Ubuntu 基础软件包",
};

export function App() {
  const [view, setView] = useState<View>("overview");
  const [report, setReport] = useState<DoctorReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [installStatus, setInstallStatus] = useState<AutomaticInstallStatus | null>(null);
  const [copied, setCopied] = useState(false);

  const refresh = useCallback(async () => {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 12_000);
    setLoading(true);
    try {
      const [next, nextInstallStatus] = await Promise.all([
        fetchDoctor(controller.signal),
        fetchInstallStatus(controller.signal).catch(() => null),
      ]);
      setReport(next);
      setInstallStatus(nextInstallStatus);
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "本机状态检查失败，请重试。");
    } finally {
      window.clearTimeout(timeout);
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
    const interval = window.setInterval(() => void refresh(), 30_000);
    return () => window.clearInterval(interval);
  }, [refresh]);

  const preflight = useMemo(
    () => report?.checks.filter((check) => check.code.startsWith("preflight.")) ?? [],
    [report],
  );
  const components = useMemo(
    () => report?.checks.filter((check) => check.code.startsWith("component.")) ?? [],
    [report],
  );
  const blockers = preflight.filter((check) => check.level === "fail");
  const warnings = preflight.filter((check) => check.level === "warn");
  const installedComponents = components.filter((check) => check.level === "pass").length;

  async function copyDoctorCommand() {
    await navigator.clipboard.writeText("airctl doctor --json");
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  }

  function downloadReport() {
    if (!report) return;
    const blob = new Blob([`${JSON.stringify(report, null, 2)}\n`], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `infinimesh-air-doctor-${Date.now()}.json`;
    link.click();
    URL.revokeObjectURL(url);
  }

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand" aria-label="Infinimesh Air">
          <span className="brand-mark"><Wind size={19} strokeWidth={2.2} /></span>
          <span>Infinimesh Air</span>
        </div>
        <div className="topbar-actions">
          <ConnectionBadge loading={loading} error={error} report={report} />
          <button
            className="icon-button"
            type="button"
            aria-label="重新检查本机状态"
            title="重新检查本机状态"
            onClick={() => void refresh()}
            disabled={loading}
          >
            <RefreshCw size={17} className={loading ? "spin" : ""} />
          </button>
        </div>
      </header>

      <aside className="sidebar">
        <nav aria-label="Air 节点导航">
          {navigation.map((item) => {
            const Icon = item.icon;
            return (
              <button
                key={item.id}
                type="button"
                className={`nav-button ${view === item.id ? "active" : ""}`}
                onClick={() => setView(item.id)}
                aria-current={view === item.id ? "page" : undefined}
              >
                <Icon size={17} />
                <span>{item.label}</span>
                {item.id === "diagnostics" && blockers.length > 0 && (
                  <small>{blockers.length}</small>
                )}
              </button>
            );
          })}
        </nav>
        <div className="sidebar-node">
          <span className="node-icon"><HardDrive size={16} /></span>
          <span>
            <strong>本机节点</strong>
            <small>{report ? `目标 · ${targetLabel(report.target)}` : "正在识别目标平台"}</small>
          </span>
        </div>
        <div className="sidebar-footer">
          <ShieldCheck size={15} />
          <span>本地授权 · Cloud 不读取凭据</span>
        </div>
      </aside>

      <main className="workspace">
        {error && (
          <div className="error-banner" role="alert">
            <CloudOff size={17} />
            <span>{error}</span>
            <button className="error-retry" type="button" onClick={() => void refresh()} disabled={loading}>
              <RefreshCw size={14} className={loading ? "spin" : ""} /> 重新检查
            </button>
            <button className="error-close" type="button" onClick={() => setError("")} aria-label="关闭错误">
              <X size={14} />
            </button>
          </div>
        )}

        {view === "overview" && (
          <Overview
            report={report}
            loading={loading}
            preflight={preflight}
            components={components}
            blockers={blockers.length}
            warnings={warnings.length}
            installedComponents={installedComponents}
            onOpenDiagnostics={() => setView("diagnostics")}
          />
        )}
        {view === "setup" && (
          <Setup
            report={report}
            installStatus={installStatus}
            blockers={blockers}
            loading={loading}
            onRefresh={refresh}
            onOpenProvider={() => setView("provider")}
          />
        )}
        {view === "provider" && <ProviderView components={components} />}
        {view === "templates" && (
          <TemplatesView report={report} doctorLoading={loading} onRefreshDoctor={refresh} />
        )}
        {view === "workspaces" && <Workspaces />}
        {view === "network" && <NetworkView components={components} />}
        {view === "input" && <InputView components={components} />}
        {view === "support" && <SupportView components={components} />}
        {view === "diagnostics" && (
          <Diagnostics
            report={report}
            checks={report?.checks ?? []}
            copied={copied}
            onCopy={() => void copyDoctorCommand()}
            onDownload={downloadReport}
          />
        )}
      </main>
    </div>
  );
}

function Overview(props: {
  report: DoctorReport | null;
  loading: boolean;
  preflight: DoctorCheck[];
  components: DoctorCheck[];
  blockers: number;
  warnings: number;
  installedComponents: number;
  onOpenDiagnostics: () => void;
}) {
  const ready = props.report?.install_ready === true;
  return (
    <>
      <PageHeader
        title="本机节点"
        detail={ready ? "Ubuntu 26.04 · GNOME · Wayland · 单用户" : "目标环境：Ubuntu 26.04 · GNOME · Wayland · 单用户"}
        action={<StatusPill level={ready ? "pass" : props.loading ? "unavailable" : "fail"} label={ready ? "安装就绪" : props.loading ? "检查中" : "未就绪"} />}
      />

      {!props.loading && props.report && !ready && (
        <section className="blocking-callout" aria-labelledby="platform-blocked-title">
          <span className="callout-icon"><TriangleAlert size={19} /></span>
          <div>
            <h2 id="platform-blocked-title">这台设备不符合 Air 安装条件</h2>
            <p>{props.blockers} 个阻塞项需要解决。Air 不会在错误的平台上继续安装，也不会自动降级支持范围。</p>
          </div>
          <button type="button" className="secondary-button" onClick={props.onOpenDiagnostics}>
            查看诊断 <ChevronRight size={15} />
          </button>
        </section>
      )}

      <section className="status-strip" aria-label="节点状态摘要">
        <StatusDatum label="环境预检" value={props.loading ? "检查中" : props.blockers ? `${props.blockers} 项阻塞` : "通过"} level={props.blockers ? "fail" : ready ? "pass" : "unavailable"} />
        <StatusDatum label="组件" value={`${props.installedComponents} / ${props.components.length || 9} 可用`} level={props.installedComponents ? "warn" : "unavailable"} />
        <StatusDatum label="设备服务" value="尚未配对" level="unavailable" />
        <StatusDatum label="受保护网络" value="未连接" level="unavailable" />
      </section>

      <div className="overview-grid">
        <section className="panel" aria-labelledby="checks-title">
          <SectionHeader id="checks-title" title="关键检查" detail={props.warnings ? `${props.warnings} 项提醒` : "独立探测结果"} />
          <div className="check-list">
            {props.loading && <LoadingRows />}
            {!props.loading && props.preflight.slice(0, 8).map((check) => (
              <CheckRow key={check.code} check={check} />
            ))}
          </div>
        </section>

        <section className="panel" aria-labelledby="components-title">
          <SectionHeader id="components-title" title="本机组件" detail="仅检查版本与可用性" />
          <div className="component-table">
            {props.loading && <LoadingRows count={6} />}
            {!props.loading && props.components.map((component) => (
              <div className="component-row" key={component.code}>
                <span className="component-name">{labelFor(component.code)}</span>
                <StatusPill
                  level={component.level}
                  label={component.level === "pass" ? "可用" : "未检测到"}
                  compact
                />
              </div>
            ))}
          </div>
          <div className="privacy-note">
            <LockKeyhole size={16} />
            <p>Air 只读取版本、进程状态、权限、修改时间与文件大小，不读取 Provider 配置正文。</p>
          </div>
        </section>
      </div>
    </>
  );
}

function Setup(props: {
  report: DoctorReport | null;
  installStatus: AutomaticInstallStatus | null;
  blockers: DoctorCheck[];
  loading: boolean;
  onRefresh: () => Promise<void>;
  onOpenProvider: () => void;
}) {
  const [retrying, setRetrying] = useState(false);
  const [retryError, setRetryError] = useState("");
  const ready = props.report?.install_ready === true;
  const automatic = props.installStatus;
  const missingManifest = automatic?.detail.includes("signed compatibility manifest") === true;
  const setupLevel: DoctorLevel = props.loading
    ? "unavailable"
    : !ready
      ? "fail"
      : automatic?.status === "complete"
        ? "pass"
        : automatic?.status === "paused"
          ? "warn"
          : automatic?.status === "applying"
            ? "warn"
            : "unavailable";
  const setupLabel = props.loading
    ? "正在检查"
    : !ready
      ? "环境不受支持"
      : automatic?.status === "applying"
        ? "正在自动配置"
        : automatic?.status === "paused"
          ? "配置已暂停"
          : automatic?.status === "awaiting_input"
            ? "等待本机输入"
            : automatic?.status === "complete"
              ? "配置完成"
              : "等待 Agent";

  async function retry() {
    setRetrying(true);
    setRetryError("");
    try {
      await retryAutomaticInstall();
      await props.onRefresh();
    } catch (cause) {
      setRetryError(cause instanceof Error ? cause.message : "无法继续自动配置。");
    } finally {
      setRetrying(false);
    }
  }

  const title = setupStateTitle(ready, props.loading, automatic);
  const detail = setupStateDetail(ready, props.loading, automatic);
  return (
    <>
      <PageHeader
        title="首次启动配置"
        detail="打开 Air 即开始 · 一次本机授权 · 中断后自动续跑"
        action={<StatusPill level={setupLevel} label={setupLabel} />}
      />
      <section className={`autostart-state ${setupLevel}`} aria-live="polite">
        <span className="autostart-icon">
          {props.loading || automatic?.status === "applying"
            ? <LoaderCircle size={19} className="spin" />
            : setupLevel === "fail"
              ? <TriangleAlert size={19} />
              : automatic?.status === "complete"
                ? <CheckCircle2 size={19} />
                : automatic?.status === "awaiting_input"
                  ? <ClipboardCheck size={19} />
                  : <ServerCog size={19} />}
        </span>
        <div>
          <h2>{title}</h2>
          <p>{detail}</p>
        </div>
        {automatic?.status === "paused" && !missingManifest ? (
          <button className="secondary-button" type="button" onClick={() => void retry()} disabled={retrying}>
            <Wrench size={15} className={retrying ? "spin" : ""} /> {retrying ? "正在继续" : "立即重试"}
          </button>
        ) : (
          <button className="secondary-button" type="button" onClick={() => void props.onRefresh()} disabled={props.loading}>
            <RefreshCw size={15} className={props.loading ? "spin" : ""} /> 重新检查
          </button>
        )}
      </section>
      {retryError && <div className="setup-inline-error" role="alert"><CircleAlert size={15} /><span>{retryError}</span></div>}
      <div className="setup-layout">
        <section className="panel" aria-labelledby="install-plan-title">
          <SectionHeader id="install-plan-title" title="自动配置事务" detail="无需逐步确认" />
          <ol className="step-list">
            {installationSteps.map((step, index) => {
              const state = setupStepState(index, props.report, automatic, props.loading);
              const stepDetail = setupStepDetail(index, state, automatic, props.loading);
              return (
                <li key={step}>
                  <StatusIcon level={state} />
                  <span><strong>{step}</strong><small>{stepDetail}</small></span>
                </li>
              );
            })}
          </ol>
        </section>
        <aside className="setup-aside">
          <h2>运行 Air 就是全部操作</h2>
          <p>首次打开后自动检查、安装、配置、验证和落盘。重启或断网不会要求从头操作，Air 会从最后一个未验证步骤继续。</p>
          {props.blockers.length > 0 && (
            <ul className="blocker-list">
              {props.blockers.map((blocker) => <li key={blocker.code}>{labelFor(blocker.code)}</li>)}
            </ul>
          )}
          <div className="setup-status-line">
            <LockKeyhole size={16} />
            <span><strong>系统授权</strong><small>Air 会在需要时自动弹出一次 Ubuntu 原生 polkit</small></span>
          </div>
          <div className="setup-status-line">
            <ClipboardCheck size={16} />
            <span><strong>必要输入</strong><small>仅收集 Provider 登录、网络材料和 Workspace 目录</small></span>
          </div>
          <div className="boundary-list">
            <span><Check size={14} /> 不要求安装 Rust、Node 或 Git</span>
            <span><Check size={14} /> 不要求复制或运行终端命令</span>
            <span><Check size={14} /> 验证失败只回退本步骤</span>
          </div>
          {automatic?.status === "awaiting_input" && (
            <button className="primary-button setup-next-button" type="button" onClick={props.onOpenProvider}>
              <Bot size={15} /> 配置模型 Provider <ChevronRight size={15} />
            </button>
          )}
        </aside>
      </div>
    </>
  );
}

function setupStateTitle(
  ready: boolean,
  loading: boolean,
  automatic: AutomaticInstallStatus | null,
) {
  if (loading) return "Air 正在识别这台设备";
  if (!ready) return "自动配置已在预检阶段停止";
  if (automatic?.status === "applying") return `正在配置：${phaseLabel(automatic.phase)}`;
  if (automatic?.status === "paused") return missingManifestDetail(automatic.detail)
    ? "缺少正式签名兼容清单"
    : `配置暂停：${phaseLabel(automatic.phase)}`;
  if (automatic?.status === "awaiting_input") return "软件已就绪，等待本机必要输入";
  if (automatic?.status === "complete") return "这台设备已完成配置";
  return "环境通过，等待 air-agentd 自动开始";
}

function setupStateDetail(
  ready: boolean,
  loading: boolean,
  automatic: AutomaticInstallStatus | null,
) {
  if (loading) return "检查完成后会自动继续，不需要运行命令或逐项安装。";
  if (!ready) return "Air 不会在错误的平台上尝试安装或自动降低支持要求。";
  if (automatic?.status === "paused" && missingManifestDetail(automatic.detail)) {
    return "基础环境已完成，但发布包没有真实版本、官方地址、SHA-256 和发布签名；Air 不会用占位数据下载安装。";
  }
  if (automatic?.status === "paused") {
    return "本步骤没有通过独立验证，已停止后续修改。修复后可立即重试，或等待 Agent 自动恢复。";
  }
  if (automatic?.status === "awaiting_input") {
    return "接下来只收集 Provider、网络、Workspace、配对和远程支持所需的本机输入，凭据不会上传到 Cloud。";
  }
  if (automatic?.status === "complete") return "所有安装、用户配置和独立检查均已通过。";
  return "air-agentd 启动后会自动请求一次 Ubuntu 管理员授权并继续完整事务。";
}

function setupStepState(
  index: number,
  report: DoctorReport | null,
  automatic: AutomaticInstallStatus | null,
  loading: boolean,
): DoctorLevel {
  if (loading || !report) return "unavailable";
  const passed = (codes: string[]) => codes.every((code) =>
    report.checks.some((check) => check.code === code && check.level === "pass"));
  const preflightBlocked = report.checks.some((check) =>
    check.code.startsWith("preflight.") && check.level === "fail");
  const checks: string[][] = [
    [],
    ["service.air_sysd.manifest"],
    ["component.ubuntu_packages"],
    ["service.air_sysd.transport", "service.air_sysd.system_services"],
    ["component.claude", "component.codex", "component.cc_switch", "component.happy"],
    ["component.openvpn", "component.v2raya"],
    ["component.ibus", "component.rime"],
    ["component.rustdesk"],
    ["service.air_sysd.system_services", "component.happy"],
    [],
    [],
  ];
  if (index === 0) return preflightBlocked ? "fail" : "pass";
  const required = checks[index];
  if (required?.length && passed(required)) return "pass";
  if (automatic?.status === "applying" && phaseStep(automatic.phase) === index) return "warn";
  if (automatic?.status === "paused" && phaseStep(automatic.phase) === index) return "warn";
  return "unavailable";
}

function setupStepDetail(
  index: number,
  state: DoctorLevel,
  automatic: AutomaticInstallStatus | null,
  loading: boolean,
) {
  if (loading) return "正在读取本机状态";
  if (state === "pass") return "已独立验证";
  if (state === "fail") return "存在阻塞项";
  if (phaseStep(automatic?.phase ?? "") === index) {
    return automatic?.status === "paused" ? "已暂停，未继续修改" : "正在执行并验证";
  }
  if (index >= 9 && automatic?.status === "awaiting_input") return "等待本机输入";
  return "等待前置步骤";
}

function phaseStep(phase: string) {
  if (phase === "preflight") return 0;
  if (phase === "ubuntu_packages") return 2;
  if (["chatgpt_desktop", "codex_cli", "claude_desktop", "claude_code", "cc_switch", "happy_infinimesh"].includes(phase)) return 4;
  if (["v2raya", "v2ray_core"].includes(phase)) return 5;
  if (phase === "rime_ice" || phase === "input_method") return 6;
  if (phase === "rustdesk") return 7;
  if (phase === "services") return 8;
  if (phase === "local_configuration") return 9;
  return -1;
}

function phaseLabel(phase: string) {
  return {
    preflight: "环境预检",
    ubuntu_packages: "Ubuntu 软件包",
    chatgpt_desktop: "ChatGPT Desktop",
    codex_cli: "Codex CLI",
    claude_desktop: "Claude Desktop",
    claude_code: "Claude Code",
    cc_switch: "CC Switch",
    happy_infinimesh: "Happy",
    v2raya: "v2rayA",
    v2ray_core: "代理 Core",
    rime_ice: "雾凇拼音",
    rustdesk: "RustDesk",
    services: "后台服务",
    input_method: "中文输入",
    local_configuration: "本机配置",
  }[phase] ?? "自动配置";
}

function missingManifestDetail(detail: string) {
  return detail.includes("signed compatibility manifest");
}

function ProviderView({ components }: { components: DoctorCheck[] }) {
  const [busy, setBusy] = useState<"open" | "save_codex" | "save_claude" | "login_codex" | "login_claude" | ProviderId | "">("");
  const [activeTool, setActiveTool] = useState<ProviderId>("codex");
  const [loginPolling, setLoginPolling] = useState<ProviderId | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [tested, setTested] = useState<Partial<Record<ProviderId, boolean>>>({});
  const [codexConfiguration, setCodexConfiguration] = useState<CodexConfigurationStatus | null>(null);
  const [claudeConfiguration, setClaudeConfiguration] = useState<ClaudeConfigurationStatus | null>(null);
  const [configurationLoading, setConfigurationLoading] = useState(true);
  const [codexAuthMethod, setCodexAuthMethod] = useState<CodexAuthMethod>("chatgpt");
  const [codexApiKey, setCodexApiKey] = useState("");
  const [showCodexApiKey, setShowCodexApiKey] = useState(false);
  const [codexModel, setCodexModel] = useState("");
  const [codexBaseUrl, setCodexBaseUrl] = useState("");
  const [codexPermissions, setCodexPermissions] = useState<CodexPermissions>("workspace_write");
  const [claudeAuthMethod, setClaudeAuthMethod] = useState<ClaudeAuthMethod>("claude_account");
  const [claudeApiKey, setClaudeApiKey] = useState("");
  const [showClaudeApiKey, setShowClaudeApiKey] = useState(false);
  const [claudeModel, setClaudeModel] = useState("");
  const [claudeBaseUrl, setClaudeBaseUrl] = useState("");
  const [claudePermissions, setClaudePermissions] = useState<ClaudePermissions>("workspace_write");
  const ccSwitch = componentInstalled(components, "component.cc_switch");
  const providers: Array<{ id: ProviderId; name: string; component: string; client: string }> = [
    { id: "claude", name: "Claude", component: "component.claude", client: "Claude Desktop / Claude Code" },
    { id: "codex", name: "OpenAI", component: "component.codex", client: "ChatGPT Desktop / Codex CLI" },
  ];

  const loadConfiguration = useCallback(async () => {
    setConfigurationLoading(true);
    try {
      const [codex, claude] = await Promise.all([
        fetchCodexConfiguration(),
        fetchClaudeConfiguration(),
      ]);
      setCodexConfiguration(codex);
      setCodexAuthMethod(codex.auth_method ?? "chatgpt");
      setCodexModel(codex.model ?? "");
      setCodexBaseUrl(codex.base_url ?? "");
      setCodexPermissions(codex.permissions ?? "workspace_write");
      setClaudeConfiguration(claude);
      setClaudeAuthMethod(claude.auth_method ?? "claude_account");
      setClaudeModel(claude.model ?? "");
      setClaudeBaseUrl(claude.base_url ?? "");
      setClaudePermissions(claude.permissions ?? "workspace_write");
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法读取 Agent 配置状态。");
    } finally {
      setConfigurationLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadConfiguration();
  }, [loadConfiguration]);

  useEffect(() => {
    if (!loginPolling) return;
    let cancelled = false;
    let attempts = 0;
    let timer = 0;

    const poll = async () => {
      try {
        const next = loginPolling === "codex"
          ? await fetchCodexConfiguration()
          : await fetchClaudeConfiguration();
        if (cancelled) return;
        if (loginPolling === "codex") setCodexConfiguration(next as CodexConfigurationStatus);
        else setClaudeConfiguration(next as ClaudeConfigurationStatus);
        if (next.login_detected) {
          setLoginPolling(null);
          setNotice(`${loginPolling === "codex" ? "Codex" : "Claude Code"} 账号登录已验证。`);
          return;
        }
      } catch {
        // The official login process can briefly hold its local credential store.
      }
      attempts += 1;
      if (attempts >= 48) {
        setLoginPolling(null);
        setNotice("尚未检测到登录结果；完成官方登录后可重新打开本页检查。");
        return;
      }
      timer = window.setTimeout(() => void poll(), 2500);
    };

    timer = window.setTimeout(() => void poll(), 1200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [loginPolling]);

  async function openSettings() {
    setBusy("open");
    setError("");
    try {
      await openCcSwitch();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法打开 CC Switch。");
    } finally {
      setBusy("");
    }
  }

  async function beginAccountLogin(provider: ProviderId) {
    setBusy(provider === "codex" ? "login_codex" : "login_claude");
    setError("");
    setNotice("");
    try {
      await startProviderLogin(provider);
      setLoginPolling(provider);
      setNotice(`已启动 ${provider === "codex" ? "Codex" : "Claude Code"} 官方账号登录，正在等待本机验证。`);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法启动官方账号登录。");
    } finally {
      setBusy("");
    }
  }

  async function runTest(provider: ProviderId) {
    setBusy(provider);
    setError("");
    try {
      await testProvider(provider);
      setTested((current) => ({ ...current, [provider]: true }));
    } catch (cause) {
      setTested((current) => ({ ...current, [provider]: false }));
      setError(cause instanceof Error ? cause.message : "Provider 连通性测试失败。");
    } finally {
      setBusy("");
    }
  }

  async function saveCodexConfiguration(event: React.FormEvent) {
    event.preventDefault();
    setBusy("save_codex");
    setError("");
    setNotice("");
    try {
      const next = await configureCodex({
        auth_method: codexAuthMethod,
        api_key: codexAuthMethod === "api_key" && codexApiKey ? codexApiKey : undefined,
        model: codexModel.trim() || undefined,
        base_url: codexBaseUrl.trim() || undefined,
        permissions: codexPermissions,
      });
      setCodexConfiguration(next);
      setCodexApiKey("");
      setShowCodexApiKey(false);
      setNotice(configurationNotice(next.status, "Codex", "ChatGPT 账号"));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Codex 配置未能保存。");
    } finally {
      setBusy("");
    }
  }

  async function saveClaudeConfiguration(event: React.FormEvent) {
    event.preventDefault();
    setBusy("save_claude");
    setError("");
    setNotice("");
    try {
      const next = await configureClaude({
        auth_method: claudeAuthMethod,
        api_key: claudeAuthMethod === "api_key" && claudeApiKey ? claudeApiKey : undefined,
        model: claudeModel.trim() || undefined,
        base_url: claudeBaseUrl.trim() || undefined,
        permissions: claudePermissions,
      });
      setClaudeConfiguration(next);
      setClaudeApiKey("");
      setShowClaudeApiKey(false);
      setNotice(configurationNotice(next.status, "Claude Code", "Claude 账号"));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Claude Code 配置未能保存。");
    } finally {
      setBusy("");
    }
  }

  const codexState = codexConfiguration?.status ?? "not_configured";
  const claudeState = claudeConfiguration?.status ?? "not_configured";
  const activeState = activeTool === "codex" ? codexState : claudeState;
  const activeToolName = activeTool === "codex" ? "Codex" : "Claude Code";
  const codexKeyRequired = codexAuthMethod === "api_key"
    && !(codexConfiguration?.auth_method === "api_key"
      && (codexConfiguration.api_key_staged
        || (codexConfiguration.status === "applied" && codexConfiguration.login_detected)));
  const claudeKeyRequired = claudeAuthMethod === "api_key"
    && !(claudeConfiguration?.auth_method === "api_key" && claudeConfiguration.api_key_stored);

  function selectTool(tool: ProviderId) {
    setActiveTool(tool);
    setError("");
    setNotice("");
  }

  return (
    <>
      <PageHeader
        title="模型与 Agent"
        detail="Codex 与 Claude Code 自动配置 · 凭据不离开这台 Ubuntu 设备"
        action={configurationLoading
          ? <StatusPill level="unavailable" label="读取中" />
          : <StatusPill level={configurationLevel(activeState)} label={configurationLabel(activeState, activeToolName)} />}
      />
      {error && <div className="template-message error" role="alert"><CircleAlert size={15} /><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
      {notice && <div className="template-message success" role="status"><CheckCircle2 size={15} /><span>{notice}</span><button type="button" onClick={() => setNotice("")} aria-label="关闭提示"><X size={14} /></button></div>}

      <div className="provider-tool-switch" role="tablist" aria-label="选择要配置的 Agent">
        <button type="button" role="tab" aria-selected={activeTool === "codex"} aria-controls="codex-config-panel" className={activeTool === "codex" ? "active" : ""} onClick={() => selectTool("codex")}>
          <Terminal size={15} />
          <span>Codex CLI</span>
          <StatusPill level={configurationLevel(codexState)} label={configurationLabel(codexState, "Codex")} compact />
        </button>
        <button type="button" role="tab" aria-selected={activeTool === "claude"} aria-controls="claude-config-panel" className={activeTool === "claude" ? "active" : ""} onClick={() => selectTool("claude")}>
          <Bot size={15} />
          <span>Claude Code</span>
          <StatusPill level={configurationLevel(claudeState)} label={configurationLabel(claudeState, "Claude Code")} compact />
        </button>
      </div>

      {activeTool === "codex" && <section id="codex-config-panel" role="tabpanel" className="provider-config-layout" aria-labelledby="codex-config-title">
        <form className="provider-config-form" onSubmit={(event) => void saveCodexConfiguration(event)}>
          <SectionHeader id="codex-config-title" title="Codex 自动配置" detail="保存后立即应用，未安装时自动排队" />

          <fieldset className="provider-choice-field">
            <legend>登录方式</legend>
            <div className="segmented-control" role="radiogroup" aria-label="Codex 登录方式">
              <button type="button" role="radio" aria-checked={codexAuthMethod === "chatgpt"} className={codexAuthMethod === "chatgpt" ? "active" : ""} onClick={() => setCodexAuthMethod("chatgpt")}>
                ChatGPT 账号
              </button>
              <button type="button" role="radio" aria-checked={codexAuthMethod === "api_key"} className={codexAuthMethod === "api_key" ? "active" : ""} onClick={() => setCodexAuthMethod("api_key")}>
                API Key
              </button>
            </div>
          </fieldset>

          {codexAuthMethod === "api_key" && (
            <div className="provider-field provider-field-wide">
              <label htmlFor="codex-api-key">OpenAI API Key {codexKeyRequired ? "" : "（留空保留当前登录）"}</label>
              <span className="secret-input">
                <KeyRound size={15} />
                <input
                  id="codex-api-key"
                  type={showCodexApiKey ? "text" : "password"}
                  value={codexApiKey}
                  onChange={(event) => setCodexApiKey(event.target.value)}
                  placeholder={codexKeyRequired ? "sk-..." : "已安全配置"}
                  minLength={codexKeyRequired ? 8 : undefined}
                  maxLength={4096}
                  required={codexKeyRequired}
                  autoComplete="off"
                  spellCheck={false}
                />
                <button type="button" onClick={() => setShowCodexApiKey((shown) => !shown)} aria-label={showCodexApiKey ? "隐藏 API Key" : "显示 API Key"} title={showCodexApiKey ? "隐藏 API Key" : "显示 API Key"}>
                  {showCodexApiKey ? <EyeOff size={15} /> : <Eye size={15} />}
                </button>
              </span>
            </div>
          )}

          <div className="provider-fields-grid">
            <label className="provider-field">
              <span>默认模型（可选）</span>
              <input value={codexModel} onChange={(event) => setCodexModel(event.target.value)} placeholder="使用 Codex 默认模型" maxLength={128} spellCheck={false} />
            </label>
            <label className="provider-field">
              <span>OpenAI Base URL（可选）</span>
              <input type="url" value={codexBaseUrl} onChange={(event) => setCodexBaseUrl(event.target.value)} placeholder="https://api.example.com/v1" maxLength={512} spellCheck={false} />
            </label>
          </div>

          <fieldset className="provider-choice-field">
            <legend>默认权限</legend>
            <div className="segmented-control" role="radiogroup" aria-label="Codex 默认权限">
              <button type="button" role="radio" aria-checked={codexPermissions === "read_only"} className={codexPermissions === "read_only" ? "active" : ""} onClick={() => setCodexPermissions("read_only")}>
                只读
              </button>
              <button type="button" role="radio" aria-checked={codexPermissions === "workspace_write"} className={codexPermissions === "workspace_write" ? "active" : ""} onClick={() => setCodexPermissions("workspace_write")}>
                Workspace 可写
              </button>
            </div>
          </fieldset>

          <div className="provider-form-actions">
            <span><LockKeyhole size={14} /> API Key 登录完成后从 Keyring 清除</span>
            <button className="primary-button" type="submit" disabled={busy !== "" || configurationLoading || (codexKeyRequired && codexApiKey.length < 8)}>
              {busy === "save_codex" ? <LoaderCircle size={15} className="spin" /> : <Save size={15} />}
              {busy === "save_codex" ? "正在应用" : "保存并应用"}
            </button>
          </div>
        </form>

        <aside className={`provider-config-summary ${configurationLevel(codexState)}`} aria-live="polite">
          <span className="provider-summary-icon">{configurationStateIcon(codexState)}</span>
          <div>
            <strong>{configurationLoading ? "正在读取配置" : configurationLabel(codexState, "Codex")}</strong>
            <p>{configurationDescription(codexState, "Codex", "ChatGPT OAuth")}</p>
          </div>
          <dl>
            <div><dt>Codex CLI</dt><dd>{codexConfiguration?.codex_installed ? "已安装" : "等待安装"}</dd></div>
            <div><dt>登录</dt><dd>{codexConfiguration?.login_detected ? "已验证" : codexConfiguration?.api_key_staged ? "密钥已暂存" : "未验证"}</dd></div>
            <div><dt>凭据存储</dt><dd>GNOME Keyring</dd></div>
          </dl>
          {codexState === "awaiting_login" && (
            <button className="secondary-button provider-login-button" type="button" onClick={() => void beginAccountLogin("codex")} disabled={busy !== "" || loginPolling !== null}>
              {loginPolling === "codex" ? <LoaderCircle size={15} className="spin" /> : <ExternalLink size={15} />}
              {loginPolling === "codex" ? "等待登录" : "打开 ChatGPT 登录"}
            </button>
          )}
        </aside>
      </section>}

      {activeTool === "claude" && <section id="claude-config-panel" role="tabpanel" className="provider-config-layout" aria-labelledby="claude-config-title">
        <form className="provider-config-form" onSubmit={(event) => void saveClaudeConfiguration(event)}>
          <SectionHeader id="claude-config-title" title="Claude Code 自动配置" detail="保存后立即应用，未安装时自动排队" />

          <fieldset className="provider-choice-field">
            <legend>登录方式</legend>
            <div className="segmented-control" role="radiogroup" aria-label="Claude Code 登录方式">
              <button type="button" role="radio" aria-checked={claudeAuthMethod === "claude_account"} className={claudeAuthMethod === "claude_account" ? "active" : ""} onClick={() => setClaudeAuthMethod("claude_account")}>
                Claude 账号
              </button>
              <button type="button" role="radio" aria-checked={claudeAuthMethod === "api_key"} className={claudeAuthMethod === "api_key" ? "active" : ""} onClick={() => setClaudeAuthMethod("api_key")}>
                API Key
              </button>
            </div>
          </fieldset>

          {claudeAuthMethod === "api_key" && (
            <div className="provider-field provider-field-wide">
              <label htmlFor="claude-api-key">Anthropic API Key {claudeKeyRequired ? "" : "（留空保留当前密钥）"}</label>
              <span className="secret-input">
                <KeyRound size={15} />
                <input
                  id="claude-api-key"
                  type={showClaudeApiKey ? "text" : "password"}
                  value={claudeApiKey}
                  onChange={(event) => setClaudeApiKey(event.target.value)}
                  placeholder={claudeKeyRequired ? "sk-ant-..." : "已安全配置"}
                  minLength={claudeKeyRequired ? 8 : undefined}
                  maxLength={4096}
                  required={claudeKeyRequired}
                  autoComplete="off"
                  spellCheck={false}
                />
                <button type="button" onClick={() => setShowClaudeApiKey((shown) => !shown)} aria-label={showClaudeApiKey ? "隐藏 API Key" : "显示 API Key"} title={showClaudeApiKey ? "隐藏 API Key" : "显示 API Key"}>
                  {showClaudeApiKey ? <EyeOff size={15} /> : <Eye size={15} />}
                </button>
              </span>
            </div>
          )}

          <div className="provider-fields-grid">
            <label className="provider-field">
              <span>默认模型（可选）</span>
              <input value={claudeModel} onChange={(event) => setClaudeModel(event.target.value)} placeholder="使用 Claude Code 默认模型" maxLength={128} spellCheck={false} />
            </label>
            <label className="provider-field">
              <span>Anthropic Base URL（可选）</span>
              <input type="url" value={claudeBaseUrl} onChange={(event) => setClaudeBaseUrl(event.target.value)} placeholder="https://api.example.com" maxLength={512} spellCheck={false} />
            </label>
          </div>

          <fieldset className="provider-choice-field">
            <legend>默认权限</legend>
            <div className="segmented-control" role="radiogroup" aria-label="Claude Code 默认权限">
              <button type="button" role="radio" aria-checked={claudePermissions === "read_only"} className={claudePermissions === "read_only" ? "active" : ""} onClick={() => setClaudePermissions("read_only")}>
                Plan / 只读
              </button>
              <button type="button" role="radio" aria-checked={claudePermissions === "workspace_write"} className={claudePermissions === "workspace_write" ? "active" : ""} onClick={() => setClaudePermissions("workspace_write")}>
                Workspace 可写
              </button>
            </div>
          </fieldset>

          <div className="provider-form-actions">
            <span><LockKeyhole size={14} /> API Key 持续保存在 GNOME Keyring</span>
            <button className="primary-button" type="submit" disabled={busy !== "" || configurationLoading || (claudeKeyRequired && claudeApiKey.length < 8)}>
              {busy === "save_claude" ? <LoaderCircle size={15} className="spin" /> : <Save size={15} />}
              {busy === "save_claude" ? "正在应用" : "保存并应用"}
            </button>
          </div>
        </form>

        <aside className={`provider-config-summary ${configurationLevel(claudeState)}`} aria-live="polite">
          <span className="provider-summary-icon">{configurationStateIcon(claudeState)}</span>
          <div>
            <strong>{configurationLoading ? "正在读取配置" : configurationLabel(claudeState, "Claude Code")}</strong>
            <p>{configurationDescription(claudeState, "Claude Code", "Claude 账号登录")}</p>
          </div>
          <dl>
            <div><dt>Claude Code</dt><dd>{claudeConfiguration?.claude_installed ? "已安装" : "等待安装"}</dd></div>
            <div><dt>认证</dt><dd>{claudeConfiguration?.login_detected ? claudeConfiguration.auth_method === "api_key" ? "密钥已接入" : "已验证" : "未验证"}</dd></div>
            <div><dt>凭据存储</dt><dd>GNOME Keyring</dd></div>
          </dl>
          {claudeState === "awaiting_login" && (
            <button className="secondary-button provider-login-button" type="button" onClick={() => void beginAccountLogin("claude")} disabled={busy !== "" || loginPolling !== null}>
              {loginPolling === "claude" ? <LoaderCircle size={15} className="spin" /> : <ExternalLink size={15} />}
              {loginPolling === "claude" ? "等待登录" : "打开 Claude 登录"}
            </button>
          )}
        </aside>
      </section>}

      <section className="provider-control-band">
        <div className="provider-control-icon"><AppWindow size={20} /></div>
        <div>
          <h2>桌面客户端与更多 Provider</h2>
          <p>ChatGPT Desktop 与 Claude Desktop 的首次 OAuth 仍在各自窗口完成；CC Switch 继续管理额外 Provider。</p>
        </div>
        <button className="primary-button" type="button" onClick={() => void openSettings()} disabled={!ccSwitch || busy !== ""}>
          {busy === "open" ? <LoaderCircle size={15} className="spin" /> : <ExternalLink size={15} />}
          打开 CC Switch
        </button>
      </section>
      <section className="provider-list" aria-labelledby="provider-list-title">
        <SectionHeader id="provider-list-title" title="连接检查" detail="在隔离目录执行最小请求" />
        {providers.map((provider) => {
          const installed = componentInstalled(components, provider.component);
          const result = tested[provider.id];
          return (
            <div className="provider-row" key={provider.id}>
              <span className="provider-logo"><Bot size={17} /></span>
              <span className="provider-name">
                <strong>{provider.name}</strong>
                <small>{provider.client}</small>
              </span>
              <StatusPill
                level={result === true ? "pass" : result === false ? "fail" : installed ? "warn" : "unavailable"}
                label={result === true ? "请求通过" : result === false ? "检查失败" : installed ? "客户端可用" : "客户端缺失"}
                compact
              />
              <button className="secondary-button" type="button" onClick={() => void runTest(provider.id)} disabled={!installed || busy !== ""}>
                {busy === provider.id ? <LoaderCircle size={14} className="spin" /> : <Play size={14} />}
                测试
              </button>
            </div>
          );
        })}
      </section>
      <section className="policy-band provider-boundary">
        <ShieldCheck size={19} />
        <div><strong>测试不会读取或回显密钥</strong><p>Claude/Codex 使用自身的本机配置发起请求；Air 仅接收退出状态和固定探针结果。</p></div>
      </section>
    </>
  );
}

function configurationLabel(state: ProviderConfigurationState, tool: string) {
  return {
    not_configured: "尚未配置",
    pending_install: `等待 ${tool} 安装`,
    pending_apply: "等待应用",
    applied: "已自动配置",
    awaiting_login: "等待账号登录",
    error: "配置失败",
  }[state];
}

function configurationNotice(state: ProviderConfigurationState, tool: string, account: string) {
  if (state === "pending_install") return `配置已保存；${tool} 安装完成后会自动应用。`;
  if (state === "awaiting_login") return `本机设置已应用；${account}仍需完成首次交互登录。`;
  if (state === "applied") return `${tool} 配置已自动应用。`;
  return `${tool} 配置已保存。`;
}

function configurationDescription(state: ProviderConfigurationState, tool: string, interactiveLogin: string) {
  return {
    not_configured: "填写本机所需设置后，Air 会建立自动应用任务。",
    pending_install: "设置和密钥已安全保存，安装完成后无需再次填写。",
    pending_apply: `本机服务将在 ${tool} 可用后继续应用并验证。`,
    applied: "配置文件、默认权限和凭据接入已完成。",
    awaiting_login: `非敏感设置已写入；${interactiveLogin}需要本机交互。`,
    error: "配置意图仍保留在本机，请修正错误后再次保存。",
  }[state];
}

function configurationLevel(state: ProviderConfigurationState): DoctorLevel {
  if (state === "applied") return "pass";
  if (state === "error") return "fail";
  if (["pending_install", "pending_apply", "awaiting_login"].includes(state)) return "warn";
  return "unavailable";
}

function configurationStateIcon(state: ProviderConfigurationState) {
  if (state === "applied") return <CheckCircle2 size={19} />;
  if (state === "error") return <TriangleAlert size={19} />;
  if (state === "pending_install") return <Download size={19} />;
  if (state === "pending_apply") return <LoaderCircle size={19} />;
  if (state === "awaiting_login") return <KeyRound size={19} />;
  return <Bot size={19} />;
}

function Workspaces() {
  const [workspaces, setWorkspaces] = useState<WorkspaceEntry[]>([]);
  const [mode, setMode] = useState<"create" | "add">("create");
  const [name, setName] = useState("");
  const [existingPath, setExistingPath] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [revokeArmed, setRevokeArmed] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setWorkspaces((await fetchWorkspaces()).workspaces);
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法读取 Workspace。");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const workspace = mode === "create"
        ? await createWorkspace(name)
        : await addWorkspace(existingPath.trim());
      if (mode === "create") setName("");
      else setExistingPath("");
      setMessage(mode === "create"
        ? `已创建并授权 ${workspaceLabel(workspace.path)}。`
        : `已授权现有目录 ${workspaceLabel(workspace.path)}。`);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Workspace 创建失败。");
    } finally {
      setBusy(false);
    }
  }

  async function revoke(path: string) {
    if (revokeArmed !== path) {
      setRevokeArmed(path);
      setMessage("");
      setError("");
      return;
    }
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const removed = await removeWorkspace(path);
      setRevokeArmed(null);
      setMessage(`已撤销 ${workspaceLabel(removed.path)} 的授权；目录内容未更改。`);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Workspace 授权撤销失败。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <PageHeader title="Workspace" detail="Agent 只能访问用户显式创建或授权的目录" action={<StatusPill level={workspaces.length ? "pass" : "unavailable"} label={`${workspaces.length} 个目录`} />} />
      {error && <div className="template-message error" role="alert"><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
      {message && <div className="template-message success" role="status"><CheckCircle2 size={16} /><span>{message}</span><button type="button" onClick={() => setMessage("")} aria-label="关闭提示"><X size={14} /></button></div>}
      <div className="workspace-mode-switch segmented-control" role="radiogroup" aria-label="Workspace 添加方式">
        <button type="button" role="radio" aria-checked={mode === "create"} className={mode === "create" ? "active" : ""} onClick={() => setMode("create")}>新建目录</button>
        <button type="button" role="radio" aria-checked={mode === "add"} className={mode === "add" ? "active" : ""} onClick={() => setMode("add")}>添加现有目录</button>
      </div>
      <form className="workspace-create" onSubmit={(event) => void submit(event)}>
        <span className="workspace-create-icon">{mode === "create" ? <FolderPlus size={19} /> : <FolderOpen size={19} />}</span>
        <label>
          <span>{mode === "create" ? "新 Workspace" : "现有目录路径"}</span>
          {mode === "create"
            ? <input value={name} onChange={(event) => setName(event.target.value)} placeholder="例如：产品开发" maxLength={64} required />
            : <input value={existingPath} onChange={(event) => setExistingPath(event.target.value)} placeholder="/home/user/projects/example" maxLength={4096} spellCheck={false} required />}
        </label>
        <button className="primary-button" type="submit" disabled={busy || (mode === "create" ? name.trim().length === 0 : !existingPath.trim().startsWith("/"))}>
          {busy ? <LoaderCircle size={15} className="spin" /> : mode === "create" ? <FolderPlus size={15} /> : <FolderOpen size={15} />}
          {mode === "create" ? "创建并授权" : "授权目录"}
        </button>
      </form>
      <section className="workspace-list" aria-labelledby="workspace-list-title">
        <SectionHeader id="workspace-list-title" title="已授权目录" detail="仅保存路径与添加时间" />
        {loading ? (
          <div className="template-loading"><LoaderCircle size={17} className="spin" />正在读取</div>
        ) : workspaces.length === 0 ? (
          <div className="template-empty"><FolderKanban size={25} /><strong>尚无 Workspace</strong><span>新建或授权现有目录后即可由本机 Agent 使用</span></div>
        ) : workspaces.map((workspace) => (
          <div className="workspace-row" key={workspace.path}>
            <FolderKanban size={17} />
            <span><strong>{workspaceLabel(workspace.path)}</strong><small>{workspace.path}</small></span>
            <time dateTime={workspace.added_at}>{formatTime(workspace.added_at)}</time>
            <button
              className={`workspace-revoke${revokeArmed === workspace.path ? " armed" : ""}`}
              type="button"
              onClick={() => void revoke(workspace.path)}
              disabled={busy}
              aria-label={revokeArmed === workspace.path ? `确认撤销 ${workspaceLabel(workspace.path)} 的授权` : `撤销 ${workspaceLabel(workspace.path)} 的授权`}
              title={revokeArmed === workspace.path ? "再次点击确认；不会删除目录内容" : "撤销授权"}
            >
              <Unlink size={14} />
              {revokeArmed === workspace.path && <span>确认撤销</span>}
            </button>
          </div>
        ))}
      </section>
      <section className="policy-band">
        <ShieldCheck size={19} />
        <div><strong>默认拒绝 Workspace 外访问</strong><p>SSH 私钥、浏览器 Profile、Provider Token 和系统目录不会自动加入可见范围。</p></div>
      </section>
    </>
  );
}

function workspaceLabel(path: string) {
  return path.split("/").filter(Boolean).at(-1) ?? path;
}

function NetworkView({ components }: { components: DoctorCheck[] }) {
  const hasOpenvpn = componentInstalled(components, "component.openvpn");
  const hasV2raya = componentInstalled(components, "component.v2raya");
  const [status, setStatus] = useState<NetworkStatus | null>(null);
  const [profile, setProfile] = useState<File | null>(null);
  const [profileName, setProfileName] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setStatus(await fetchNetworkStatus());
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法读取网络状态。");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function submitProfile(event: React.FormEvent) {
    event.preventDefault();
    if (!profile) return;
    if (profile.size > 1024 * 1024) {
      setError("OpenVPN 配置文件超过 1 MiB，未上传。");
      return;
    }
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const imported = await importOpenVpn(profileName, await profile.text());
      setMessage(`已安全导入“${imported.name}”，默认不会自动连接。`);
      setProfile(null);
      setProfileName("");
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "OpenVPN 配置导入失败。");
    } finally {
      setBusy(false);
    }
  }

  async function turnOff() {
    setBusy(true);
    setError("");
    try {
      await deactivateNetwork();
      setMessage("已恢复 Air 记录的上一网络状态。");
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "网络恢复失败。");
    } finally {
      setBusy(false);
    }
  }

  const runtime = status?.runtime;
  const active = runtime?.mode !== undefined && runtime.mode !== "inactive";
  const modeLabel = runtime?.mode === "openvpn_over_v2raya"
    ? "OpenVPN over v2rayA"
    : runtime?.mode === "v2raya_transparent"
      ? "v2rayA 透明代理"
      : "未连接";
  return (
    <>
      <PageHeader title="受保护网络" detail="默认断线保护 · 无隐式直连回退" action={<StatusPill level={active && runtime?.verified ? "pass" : active ? "warn" : "unavailable"} label={loading ? "检查中" : modeLabel} />} />
      {error && <div className="template-message error" role="alert"><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
      {message && <div className="template-message success" role="status"><CheckCircle2 size={16} /><span>{message}</span><button type="button" onClick={() => setMessage("")} aria-label="关闭提示"><X size={14} /></button></div>}
      <section className="network-mode" aria-labelledby="network-mode-title">
        <SectionHeader id="network-mode-title" title="出口模式" detail="必须由本机管理员确认" />
        <div className="mode-options" role="list">
          <div className="mode-option selected" role="listitem">
            <Route size={19} />
            <span><strong>OpenVPN over v2rayA</strong><small>组织内网与固定出口的默认路径</small></span>
            <StatusPill level={hasOpenvpn && hasV2raya ? "warn" : "unavailable"} label={hasOpenvpn && hasV2raya ? "待配置" : "组件缺失"} compact />
          </div>
          <div className="mode-option" role="listitem">
            <Network size={19} />
            <span><strong>v2rayA 透明代理</strong><small>不启动 OpenVPN，仍启用 DNS/IPv6 保护</small></span>
            <StatusPill level={hasV2raya ? "warn" : "unavailable"} label={hasV2raya ? "待配置" : "组件缺失"} compact />
          </div>
        </div>
      </section>
      <form className="vpn-import" onSubmit={(event) => void submitProfile(event)}>
        <span className="workspace-create-icon"><FileUp size={19} /></span>
        <label><span>OpenVPN 配置名称</span><input value={profileName} onChange={(event) => setProfileName(event.target.value)} placeholder="例如：固定出口" maxLength={64} required /></label>
        <label className="vpn-file"><span>配置文件</span><input type="file" accept=".ovpn,.conf,text/plain" onChange={(event) => setProfile(event.target.files?.[0] ?? null)} required /></label>
        <button className="secondary-button" type="submit" disabled={busy || !profile || profileName.trim().length === 0 || !hasOpenvpn}>
          {busy ? <LoaderCircle size={15} className="spin" /> : <FileUp size={15} />} 导入
        </button>
      </form>
      <div className="two-column-bands">
        <section className="panel">
          <SectionHeader title="保护状态" detail="由 air-sysd 独立验证" />
          <PropertyRows rows={[
            ["事务状态", runtime?.status ?? "未读取"],
            ["独立验证", runtime?.verified ? "通过" : "未通过"],
            ["回滚期限", runtime?.rollback_deadline_unix ? new Date(runtime.rollback_deadline_unix * 1000).toLocaleString("zh-CN") : "无活动计时器"],
            ["保护后端", runtime?.backend_ready ? "可用" : "等待 v2rayA 适配器"],
          ]} />
          {active && <button className="secondary-button network-stop" type="button" onClick={() => void turnOff()} disabled={busy}><Power size={15} /> 恢复上一网络</button>}
        </section>
        <section className="panel">
          <SectionHeader title="直连白名单" detail="匹配流量绕过两层出口" />
          <div className="empty-inline"><CircleDashed size={20} /><span>{status ? `${status.policy.direct_whitelist.length} 条规则 · 策略 v${status.policy.version}` : "尚未读取本机语义策略"}</span></div>
          <button className="secondary-button" type="button" disabled title="需要本机管理员授权">
            <LockKeyhole size={15} /> 管理规则
          </button>
        </section>
      </div>
    </>
  );
}

function InputView({ components }: { components: DoctorCheck[] }) {
  const ibus = componentInstalled(components, "component.ibus");
  const rime = componentInstalled(components, "component.rime");
  const [status, setStatus] = useState<InputStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [replaceArmed, setReplaceArmed] = useState(false);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setStatus(await fetchInputStatus());
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法读取输入法状态。");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function runRepair(replaceExisting: boolean) {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const result = await repairInput(replaceExisting);
      setMessage(replaceExisting
        ? `已备份并替换 ${result.replaced_local_files.length} 个冲突基础文件。`
        : `修复完成，保留了 ${result.preserved_local_files.length} 个本地基础文件。`);
      setReplaceArmed(false);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "输入法修复失败。");
    } finally {
      setBusy(false);
    }
  }

  const ready = status?.managed_patch_verified === true;
  const preserved = status?.preserved_local_base_files ?? 0;
  return (
    <>
      <PageHeader
        title="中文输入"
        detail="IBus · ibus-rime · 雾凇拼音"
        action={<StatusPill level={ready ? "pass" : ibus && rime ? "warn" : "unavailable"} label={ready ? "已验证" : loading ? "检查中" : ibus && rime ? "待修复" : "未安装"} />}
      />
      {error && <div className="template-message error" role="alert"><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
      {message && <div className="template-message success" role="status"><CheckCircle2 size={16} /><span>{message}</span><button type="button" onClick={() => setMessage("")} aria-label="关闭提示"><X size={14} /></button></div>}
      <section className="panel wide-panel">
        <SectionHeader title="输入法状态" detail="用户词典始终留在本机" />
        <PropertyRows rows={[
          ["IBus", status?.ibus ?? (ibus ? "已安装，未读取版本" : "未检测到")],
          ["Rime 部署器", status?.rime_deployer ?? (rime ? "已安装，未读取版本" : "未检测到")],
          ["Air 管理的基础文件", status ? `${status.managed_base_files} 个` : "正在读取"],
          ["本地保留文件", status ? `${preserved} 个` : "正在读取"],
          ["三个 Patch", ready ? "独立验证通过" : status?.managed_patch_detail ?? "未验证"],
        ]} />
      </section>
      <section className="managed-settings">
        <h2>Air 管理的三个 Patch</h2>
        <div className="code-list">
          <code>style/inline_preedit: true</code>
          <code>style/preedit_style: composition</code>
          <code>style/cursor_type: insert</code>
        </div>
        <p>写入前完整备份；只合并这些键，其他 YAML 值和用户词典保持不变。</p>
      </section>
      <section className="support-actions input-repair-actions">
        <div>
          <h2>{preserved > 0 ? `检测到 ${preserved} 个本地基础文件` : "修复输入法配置"}</h2>
          <p>{replaceArmed ? "下一步会先备份 Rime 目录，再用已验证的 Air 基础文件替换冲突项。" : "默认保留本地修改并完成其余配置；覆盖只影响与 Air 基础包同名的冲突文件。"}</p>
        </div>
        <div className="page-actions">
          <button className="secondary-button" type="button" onClick={() => void runRepair(false)} disabled={busy || !ibus || !rime}>
            {busy ? <LoaderCircle size={15} className="spin" /> : <ShieldCheck size={15} />} 保留并修复
          </button>
          {preserved > 0 && (
            <button className={replaceArmed ? "primary-button" : "secondary-button"} type="button" onClick={() => replaceArmed ? void runRepair(true) : setReplaceArmed(true)} disabled={busy}>
              {replaceArmed ? <Wrench size={15} /> : <RefreshCw size={15} />} {replaceArmed ? "确认替换" : "使用推荐值"}
            </button>
          )}
        </div>
      </section>
    </>
  );
}

function SupportView({ components }: { components: DoctorCheck[] }) {
  const rustdesk = componentInstalled(components, "component.rustdesk");
  const [status, setStatus] = useState<SupportStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      setStatus(await fetchSupportStatus());
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "无法读取远程支持状态。");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function changeSupport(active: boolean) {
    setBusy(true);
    setError("");
    try {
      await setSupportActive(active);
      await refresh();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "远程支持操作失败。");
    } finally {
      setBusy(false);
    }
  }

  const supportActive = status?.support_active === true;
  const localDesktop = status?.session?.active === true && status.session.remote === false;
  return (
    <>
      <PageHeader
        title="远程支持"
        detail="RustDesk 活动桌面 · 用户按需授权"
        action={<StatusPill level={supportActive ? "pass" : rustdesk ? "warn" : "unavailable"} label={supportActive ? "支持已开启" : loading ? "检查中" : rustdesk ? "未开启" : "未安装"} />}
      />
      {error && <div className="template-message error" role="alert"><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="关闭错误"><X size={14} /></button></div>}
      <section className="support-flow">
        <div><span>1</span><strong>检查活动桌面</strong><small>{localDesktop ? `${status?.session?.session_type} 会话可用` : "需要本机 Wayland 或 X11 会话"}</small></div>
        <ChevronRight size={18} />
        <div><span>2</span><strong>打开 RustDesk</strong><small>凭据仅显示在 RustDesk 中</small></div>
        <ChevronRight size={18} />
        <div><span>3</span><strong>本机确认连接</strong><small>{supportActive ? "当前用户服务正在运行" : "整机系统服务保持关闭"}</small></div>
      </section>
      <section className="support-actions">
        <div>
          <h2>按需支持</h2>
          <p>无人值守访问、永久密码、远程提权和文件传输默认关闭，并分别授权。</p>
        </div>
        <button
          className={supportActive ? "secondary-button" : "primary-button"}
          type="button"
          onClick={() => void changeSupport(!supportActive)}
          disabled={busy || (!supportActive && (!rustdesk || !localDesktop))}
          title={!supportActive && !localDesktop ? "需要本机活动桌面" : undefined}
        >
          {busy ? <LoaderCircle size={16} className="spin" /> : supportActive ? <X size={16} /> : <AppWindow size={16} />}
          {busy ? "正在处理" : supportActive ? "停止远程支持" : "开始远程支持"}
        </button>
      </section>
    </>
  );
}

function Diagnostics(props: {
  report: DoctorReport | null;
  checks: DoctorCheck[];
  copied: boolean;
  onCopy: () => void;
  onDownload: () => void;
}) {
  return (
    <>
      <PageHeader
        title="诊断"
        detail={props.report ? `生成于 ${formatTime(props.report.generated_at)}` : "等待本机报告"}
        action={(
          <div className="page-actions">
            <button className="secondary-button" type="button" onClick={props.onCopy}>
              {props.copied ? <Check size={15} /> : <Terminal size={15} />}
              {props.copied ? "已复制" : "复制命令"}
            </button>
            <button className="primary-button" type="button" onClick={props.onDownload} disabled={!props.report}>
              <Download size={15} /> 下载报告
            </button>
          </div>
        )}
      />
      <div className="diagnostic-table" role="table" aria-label="Air Doctor 检查结果">
        <div className="diagnostic-head" role="row">
          <span>检查项</span><span>结果</span><span>详情</span>
        </div>
        {props.checks.map((check) => (
          <div className="diagnostic-row" role="row" key={check.code}>
            <strong>{labelFor(check.code)}</strong>
            <StatusPill level={check.level} label={levelLabel(check.level)} compact />
            <span>{describeDoctorCheck(check)}</span>
          </div>
        ))}
        {!props.checks.length && <div className="empty-inline"><LoaderCircle size={18} className="spin" /><span>正在等待本机 Doctor 报告</span></div>}
      </div>
      <section className="diagnostic-privacy">
        <LockKeyhole size={18} />
        <div><strong>诊断包采用允许清单和内容脱敏</strong><p>不会包含 Token、Cookie、CC Switch 数据、VPN 私钥、代理订阅、RustDesk 密码、Rime 用户词典或 Workspace 文件。</p></div>
      </section>
    </>
  );
}

function PageHeader({ title, detail, action }: { title: string; detail: string; action?: React.ReactNode }) {
  return (
    <header className="page-header">
      <div><h1>{title}</h1><p>{detail}</p></div>
      {action}
    </header>
  );
}

function SectionHeader({ id, title, detail }: { id?: string; title: string; detail: string }) {
  return <div className="section-header"><h2 id={id}>{title}</h2><span>{detail}</span></div>;
}

function CheckRow({ check }: { check: DoctorCheck }) {
  return (
    <div className="check-row">
      <StatusIcon level={check.level} />
      <span><strong>{labelFor(check.code)}</strong><small>{describeDoctorCheck(check)}</small></span>
      <StatusPill level={check.level} label={levelLabel(check.level)} compact />
    </div>
  );
}

function StatusDatum({ label, value, level }: { label: string; value: string; level: DoctorLevel }) {
  return <div className="status-datum"><StatusIcon level={level} /><span><small>{label}</small><strong>{value}</strong></span></div>;
}

function StatusIcon({ level }: { level: DoctorLevel }) {
  const icons = {
    pass: <CheckCircle2 size={16} />,
    warn: <CircleAlert size={16} />,
    fail: <TriangleAlert size={16} />,
    unavailable: <CircleDashed size={16} />,
  };
  return <span className={`status-icon ${level}`} aria-hidden="true">{icons[level]}</span>;
}

function StatusPill({ level, label, compact = false }: { level: DoctorLevel; label: string; compact?: boolean }) {
  return <span className={`status-pill ${level} ${compact ? "compact" : ""}`}><span />{label}</span>;
}

function ConnectionBadge({ loading, error, report }: { loading: boolean; error: string; report: DoctorReport | null }) {
  if (loading && !report) return <span className="connection-badge checking"><LoaderCircle size={14} className="spin" />正在检查</span>;
  if (error) return <span className="connection-badge offline"><CloudOff size={14} />检查失败</span>;
  return <span className="connection-badge local"><HardDrive size={14} />本机检查</span>;
}

function LoadingRows({ count = 5 }: { count?: number }) {
  return <>{Array.from({ length: count }, (_, index) => <div className="loading-row" key={index}><span /><i /></div>)}</>;
}

function PropertyRows({ rows }: { rows: Array<[string, string]> }) {
  return <div className="property-rows">{rows.map(([label, value]) => <div key={label}><span>{label}</span><strong>{value}</strong></div>)}</div>;
}

function labelFor(code: string) {
  return checkLabels[code] ?? code.replace(/^component\./, "").replace(/^preflight\./, "");
}

function levelLabel(level: DoctorLevel) {
  return { pass: "通过", warn: "提醒", fail: "阻塞", unavailable: "不可用" }[level];
}

function componentInstalled(components: DoctorCheck[], code: string) {
  return components.some((component) => component.code === code && component.level === "pass");
}

function formatTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "未知时间" : date.toLocaleString("zh-CN", { hour12: false });
}

function targetLabel(value: string) {
  return value === "ubuntu-26.04-amd64" ? "Ubuntu 26.04 x86_64" : value;
}
