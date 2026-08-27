import react from "@vitejs/plugin-react";
import { execFile } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, type Connect, type Plugin } from "vite";

const projectRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const airctl = resolve(projectRoot, "target/debug/airctl");
const allowedOrigins = new Set([
  "http://localhost:15173",
  "http://127.0.0.1:15173",
]);
const maxBodyBytes = 2 * 1024 * 1024;

type JsonObject = Record<string, unknown>;

function airctlApi(): Plugin {
  const middleware: Connect.NextHandleFunction = async (request, response, next) => {
    const url = new URL(request.url ?? "/", "http://localhost");
    if (!url.pathname.startsWith("/api/air/")) {
      next();
      return;
    }

    response.setHeader("content-type", "application/json; charset=utf-8");
    response.setHeader("cache-control", "no-store");

    try {
      if (request.method === "GET" && url.pathname === "/api/air/doctor") {
        return await sendAirctl(response, ["doctor", "--json"], 12_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/install-status") {
        return await sendAirctl(response, ["install-status", "--json"], 12_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/input") {
        return await sendAirctl(response, ["input", "status", "--json"], 20_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/workspaces") {
        return await sendAirctl(response, ["workspace", "list", "--json"]);
      }
      if (request.method === "GET" && url.pathname === "/api/air/support") {
        return await sendAirctl(response, ["remote-desktop", "status", "--json"], 20_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/network") {
        return await sendAirctl(response, ["network", "status", "--json"], 20_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/templates") {
        return await sendAirctl(response, ["template", "list", "--json"]);
      }
      if (request.method === "GET" && (url.pathname === "/api/air/provider/status"
        || url.pathname === "/api/air/provider/codex")) {
        return await sendAirctl(response, ["provider", "codex-status", "--json"], 20_000);
      }
      if (request.method === "GET" && url.pathname === "/api/air/provider/claude") {
        return await sendAirctl(response, ["provider", "claude-status", "--json"], 20_000);
      }

      const templateAction = templateActionFromPath(url.pathname);
      if (request.method === "GET" && templateAction?.action === "plan") {
        return await sendAirctl(response, ["template", "plan", templateAction.id, "--json"], 20_000);
      }

      const templateId = templateIdFromPath(url.pathname);
      if (request.method === "GET" && templateId) {
        return await sendAirctl(response, ["template", "show", templateId, "--json"]);
      }

      requireLocalMutation(request);
      if (request.method === "POST" && templateAction?.action === "apply") {
        return await sendAirctl(
          response,
          ["template", "apply", templateAction.id, "--json"],
          45 * 60_000,
        );
      }
      if (request.method === "POST" && url.pathname === "/api/air/repair") {
        await runAirctl(["repair"], 45 * 60_000);
        response.statusCode = 200;
        response.end(JSON.stringify({ ok: true }));
        return;
      }
      if (request.method === "POST" && url.pathname === "/api/air/provider/open") {
        await runAirctl(["provider", "open-cc-switch"]);
        response.statusCode = 200;
        response.end(JSON.stringify({ ok: true }));
        return;
      }
      if (request.method === "POST" && url.pathname === "/api/air/provider/login") {
        const body = await readJsonBody(request);
        if (body.provider !== "claude" && body.provider !== "codex") {
          throw new ApiError("登录工具必须是 Claude Code 或 Codex。", 400);
        }
        await runAirctl(["provider", "login", body.provider]);
        response.statusCode = 200;
        response.end(JSON.stringify({ ok: true }));
        return;
      }
      if (request.method === "POST" && url.pathname === "/api/air/provider/test") {
        const body = await readJsonBody(request);
        const provider = body.provider;
        if (provider !== "claude" && provider !== "codex") {
          throw new ApiError("Provider 必须是 Claude 或 Codex。", 400);
        }
        return await sendAirctl(response, ["provider", "test", provider, "--json"], 65_000);
      }
      if (request.method === "POST" && url.pathname === "/api/air/provider/codex") {
        const body = await readJsonBody(request);
        if (body.auth_method !== "chatgpt" && body.auth_method !== "api_key") {
          throw new ApiError("Codex 登录方式无效。", 400);
        }
        if (body.permissions !== "read_only" && body.permissions !== "workspace_write") {
          throw new ApiError("Codex 默认权限无效。", 400);
        }
        const configuration: JsonObject = {
          auth_method: body.auth_method,
          permissions: body.permissions,
        };
        optionalText(body.model, "Codex 默认模型", 128, (value) => {
          configuration.model = value;
        });
        optionalText(body.base_url, "OpenAI Base URL", 512, (value) => {
          configuration.base_url = value;
        });
        if (body.api_key !== undefined && body.api_key !== "") {
          if (typeof body.api_key !== "string"
            || body.api_key.length < 8
            || body.api_key.length > 4096
            || /\s|[\u0000-\u001f\u007f]/.test(body.api_key)) {
            throw new ApiError("API Key 必须是 8 至 4096 个不含空白的字符。", 400);
          }
          configuration.api_key = body.api_key;
        }
        return await sendAirctlInput(
          response,
          ["provider", "configure-codex", "--json"],
          JSON.stringify(configuration),
          150_000,
        );
      }
      if (request.method === "POST" && url.pathname === "/api/air/provider/claude") {
        const body = await readJsonBody(request);
        if (body.auth_method !== "claude_account" && body.auth_method !== "api_key") {
          throw new ApiError("Claude Code 登录方式无效。", 400);
        }
        if (body.permissions !== "read_only" && body.permissions !== "workspace_write") {
          throw new ApiError("Claude Code 默认权限无效。", 400);
        }
        const configuration: JsonObject = {
          auth_method: body.auth_method,
          permissions: body.permissions,
        };
        optionalText(body.model, "Claude Code 默认模型", 128, (value) => {
          configuration.model = value;
        });
        optionalText(body.base_url, "Anthropic Base URL", 512, (value) => {
          configuration.base_url = value;
        });
        if (body.api_key !== undefined && body.api_key !== "") {
          if (typeof body.api_key !== "string"
            || body.api_key.length < 8
            || body.api_key.length > 4096
            || /\s|[\u0000-\u001f\u007f]/.test(body.api_key)) {
            throw new ApiError("API Key 必须是 8 至 4096 个不含空白的字符。", 400);
          }
          configuration.api_key = body.api_key;
        }
        return await sendAirctlInput(
          response,
          ["provider", "configure-claude", "--json"],
          JSON.stringify(configuration),
          30_000,
        );
      }
      if (request.method === "POST" && url.pathname === "/api/air/input/repair") {
        const body = await readJsonBody(request);
        const args = ["input", "repair"];
        if (body.replace_existing === true) args.push("--replace-existing");
        return await sendAirctl(response, args, 5 * 60_000);
      }
      if (request.method === "POST" && url.pathname === "/api/air/workspaces/create") {
        const body = await readJsonBody(request);
        const name = requiredText(body.name, "Workspace 名称", 1, 64);
        if (name.includes("/") || name.includes("\\")) {
          throw new ApiError("Workspace 名称不能包含斜杠。", 400);
        }
        return await sendAirctl(response, ["workspace", "create", "--name", name, "--json"]);
      }
      if (request.method === "POST" && url.pathname === "/api/air/workspaces/add") {
        const body = await readJsonBody(request);
        const path = requiredAbsolutePath(body.path);
        return await sendAirctl(response, ["workspace", "add", path, "--json"]);
      }
      if (request.method === "DELETE" && url.pathname === "/api/air/workspaces") {
        const body = await readJsonBody(request);
        const path = requiredAbsolutePath(body.path);
        return await sendAirctl(response, ["workspace", "remove", path, "--json"]);
      }
      if (request.method === "POST" && url.pathname === "/api/air/support") {
        const body = await readJsonBody(request);
        const command = body.action === "start"
          ? "start-support"
          : body.action === "stop"
            ? "stop-support"
            : null;
        if (!command) throw new ApiError("远程支持操作无效。", 400);
        await runAirctl(["remote-desktop", command], 2 * 60_000);
        response.statusCode = 200;
        response.end(JSON.stringify({ ok: true }));
        return;
      }
      if (request.method === "POST" && url.pathname === "/api/air/network/deactivate") {
        return await sendAirctl(response, ["network", "chain", "down"], 2 * 60_000);
      }
      if (request.method === "POST" && url.pathname === "/api/air/network/openvpn/import") {
        const body = await readJsonBody(request);
        const name = requiredText(body.name, "OpenVPN 配置名称", 1, 64);
        const content = requiredOpenVpnContent(body.content);
        const directory = await mkdtemp(join(tmpdir(), "infinimesh-air-openvpn-"));
        const path = join(directory, "profile.ovpn");
        try {
          await writeFile(path, content, { encoding: "utf8", mode: 0o600, flag: "wx" });
          return await sendAirctl(
            response,
            ["network", "openvpn", "import", path, "--name", name, "--json"],
            2 * 60_000,
          );
        } finally {
          await rm(directory, { recursive: true, force: true });
        }
      }
      if (request.method === "POST" && url.pathname === "/api/air/templates/create") {
        const body = await readJsonBody(request);
        const args = ["template", "create", "--name", requiredText(body.name, "模板名称", 2, 80)];
        optionalText(body.description, "模板说明", 240, (value) => args.push("--description", value));
        const components = stringArray(body.components, "组件");
        if (components.length) args.push("--component", components.join(","));
        args.push("--json");
        return await sendAirctl(response, args);
      }
      if (request.method === "POST" && url.pathname === "/api/air/templates/capture") {
        const body = await readJsonBody(request);
        const args = ["template", "capture", "--name", requiredText(body.name, "模板名称", 2, 80)];
        optionalText(body.description, "模板说明", 240, (value) => args.push("--description", value));
        if (body.include_git_identity === true) args.push("--include-git-identity");
        if (body.include_workspaces === true) args.push("--include-workspaces");
        if (body.include_network_policy === true) args.push("--include-network-policy");
        args.push("--json");
        return await sendAirctl(response, args, 20_000);
      }
      if (request.method === "POST" && url.pathname === "/api/air/templates/import") {
        const body = await readJsonBody(request);
        const content = requiredFileContent(body.content);
        const directory = await mkdtemp(join(tmpdir(), "infinimesh-air-import-"));
        const path = join(directory, "upload.airtemplate");
        try {
          await writeFile(path, content, { encoding: "utf8", mode: 0o600, flag: "wx" });
          return await sendAirctl(response, ["template", "import", path, "--json"]);
        } finally {
          await rm(directory, { recursive: true, force: true });
        }
      }
      if (request.method === "DELETE" && templateId) {
        await runAirctl(["template", "delete", templateId]);
        response.statusCode = 204;
        response.end();
        return;
      }

      response.statusCode = 404;
      response.end(JSON.stringify({ error: "请求的本机 Air 接口不存在。" }));
    } catch (error) {
      response.statusCode = error instanceof ApiError ? error.status : 503;
      response.end(JSON.stringify({
        error: error instanceof Error ? error.message : "本机 Air 操作失败，请重试。",
      }));
    }
  };

  return {
    name: "infinimesh-air-local-api",
    configureServer(server) {
      server.middlewares.use(middleware);
    },
    configurePreviewServer(server) {
      server.middlewares.use(middleware);
    },
  };
}

async function sendAirctl(
  response: Parameters<Connect.NextHandleFunction>[1],
  args: string[],
  timeout = 12_000,
) {
  const stdout = await runAirctl(args, timeout);
  response.statusCode = 200;
  response.end(stdout);
}

async function sendAirctlInput(
  response: Parameters<Connect.NextHandleFunction>[1],
  args: string[],
  input: string,
  timeout: number,
) {
  const stdout = await runAirctl(args, timeout, input);
  response.statusCode = 200;
  response.end(stdout);
}

function runAirctl(args: string[], timeout = 12_000, input?: string): Promise<string> {
  return new Promise((resolvePromise, reject) => {
    const child = execFile(airctl, args, { timeout, maxBuffer: 1024 * 1024 }, (error, stdout, stderr) => {
      if (error) {
        const detail = stderr.trim();
        reject(new ApiError(
          airctlErrorMessage(detail),
          422,
        ));
        return;
      }
      resolvePromise(stdout);
    });
    if (input !== undefined) child.stdin?.end(input);
  });
}

function airctlErrorMessage(detail: string) {
  if (/unrecognized (subcommand|option)|unexpected argument/i.test(detail)) {
    return "本机 Air 组件版本与当前页面不一致。请重启 Air 完成更新后再试。";
  }
  if (/system D-Bus|air-sysd.*(offline|unavailable)|GetNetworkState/i.test(detail)) {
    return "本机 Air 系统服务尚未就绪。该操作只能在已安装 Air 的 Ubuntu 节点上使用。";
  }
  return detail || "本机 Air 组件尚未就绪。请重启 Air 完成初始化后再试。";
}

function requireLocalMutation(request: Parameters<Connect.NextHandleFunction>[0]) {
  const origin = request.headers.origin;
  if (typeof origin === "string" && !allowedOrigins.has(origin)) {
    throw new ApiError("模板修改只能从本机 Air 页面发起。", 403);
  }
}

async function readJsonBody(request: Parameters<Connect.NextHandleFunction>[0]): Promise<JsonObject> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const raw of request) {
    const chunk = Buffer.isBuffer(raw) ? raw : Buffer.from(raw);
    size += chunk.length;
    if (size > maxBodyBytes) throw new ApiError("本机 Air 请求超过 2 MiB 限制。", 413);
    chunks.push(chunk);
  }
  try {
    const value: unknown = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    if (typeof value !== "object" || value === null || Array.isArray(value)) {
      throw new Error("not an object");
    }
    return value as JsonObject;
  } catch {
    throw new ApiError("模板请求不是有效的 JSON。", 400);
  }
}

function templateIdFromPath(pathname: string) {
  const match = pathname.match(/^\/api\/air\/templates\/([a-z0-9_-]{2,96})$/);
  return match?.[1] ?? null;
}

function templateActionFromPath(pathname: string) {
  const match = pathname.match(/^\/api\/air\/templates\/([a-z0-9_-]{2,96})\/(plan|apply)$/);
  if (!match) return null;
  const id = match[1];
  const action = match[2];
  if (!id || (action !== "plan" && action !== "apply")) return null;
  return { id, action };
}

function requiredText(value: unknown, label: string, minimum: number, maximum: number) {
  if (typeof value !== "string") throw new ApiError(`${label}格式不正确。`, 400);
  const text = value.trim();
  if (text.length < minimum || text.length > maximum || /[\u0000-\u001f\u007f]/.test(text)) {
    throw new ApiError(`${label}长度应为 ${minimum} 至 ${maximum} 个字符。`, 400);
  }
  return text;
}

function requiredFileContent(value: unknown) {
  if (typeof value !== "string") throw new ApiError("模板文件格式不正确。", 400);
  if (value.length < 2 || Buffer.byteLength(value, "utf8") > 512 * 1024 || value.includes("\u0000")) {
    throw new ApiError("模板文件必须是小于 512 KiB 的文本文件。", 400);
  }
  return value;
}

function requiredOpenVpnContent(value: unknown) {
  if (typeof value !== "string") throw new ApiError("OpenVPN 配置文件格式不正确。", 400);
  const size = Buffer.byteLength(value, "utf8");
  if (size < 2 || size > 1024 * 1024 || value.includes("\u0000")) {
    throw new ApiError("OpenVPN 配置必须是小于 1 MiB 的文本文件。", 400);
  }
  return value;
}

function requiredAbsolutePath(value: unknown) {
  if (typeof value !== "string"
    || !value.startsWith("/")
    || value.length > 4096
    || /[\u0000-\u001f\u007f]/.test(value)) {
    throw new ApiError("Workspace 必须是本机绝对目录路径。", 400);
  }
  return value;
}

function optionalText(
  value: unknown,
  label: string,
  maximum: number,
  consume: (value: string) => void,
) {
  if (value === undefined || value === null || value === "") return;
  consume(requiredText(value, label, 1, maximum));
}

function stringArray(value: unknown, label: string) {
  if (!Array.isArray(value) || !value.every((item) => typeof item === "string")) {
    throw new ApiError(`${label}格式不正确。`, 400);
  }
  return [...new Set(value)];
}

class ApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

export default defineConfig({
  plugins: [react(), airctlApi()],
  server: {
    host: "127.0.0.1",
    port: 15173,
    strictPort: true,
  },
});
