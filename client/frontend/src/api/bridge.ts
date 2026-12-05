import { errorMessage } from "../format";
import type { Dashboard, LogLine, ServicesPayload, SettingsInput, Snapshot } from "./types";

// 连接断了与“服务端回了个错误”是两件事：前者（客户端正在退出、正在装新版本）等着它
// 回来就行，后者要把原因显示给人看。调用方要能分开，所以单独一个类型。
export class OfflineError extends Error {}

// 面板令牌：客户端启动时随机生成，只出现在「打开面板」那一次的地址里。这里解析
// 之后放进 sessionStorage，并立刻从地址栏抹掉——书签、截图、转发出去的链接都不带它。
// 刷新还能用是因为 sessionStorage 还在；客户端重启换了令牌，刷新会 401，重新从托盘打开。
const TOKEN_KEY = "mesh-panel-token";

function readToken(): string {
  const params = new URLSearchParams(window.location.search);
  const fromUrl = params.get("token");
  if (fromUrl) {
    sessionStorage.setItem(TOKEN_KEY, fromUrl);
    params.delete("token");
    const query = params.toString();
    history.replaceState(
      null,
      "",
      window.location.pathname + (query ? "?" + query : "") + window.location.hash,
    );
    return fromUrl;
  }
  return sessionStorage.getItem(TOKEN_KEY) ?? "";
}

const panelToken = readToken();

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { Authorization: "Bearer " + panelToken };
  const init: RequestInit = { method, headers };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  let res: Response;
  try {
    res = await fetch(path, init);
  } catch (err) {
    throw new OfflineError(errorMessage(err));
  }
  if (res.status === 401) {
    throw new Error("面板令牌无效：请从托盘的「打开面板」重新进入，或查看客户端日志里的地址。");
  }
  if (!res.ok) {
    let message = "HTTP " + res.status;
    try {
      const data = (await res.json()) as { error?: string };
      if (data?.error) message = data.error;
    } catch {
      // 非 JSON 响应就用状态码。
    }
    throw new Error(message);
  }
  if (res.status === 204) return null as T;
  return (await res.json()) as T;
}

export const bridge = {
  snapshot: () => call<Snapshot>("GET", "/api/snapshot"),
  dashboard: () => call<Dashboard>("GET", "/api/dashboard"),
  services: () => call<ServicesPayload>("GET", "/api/services"),
  logs: () => call<LogLine[]>("GET", "/api/logs"),
  reconnect: () => call<null>("POST", "/api/reconnect"),
  saveSettings: (input: SettingsInput) => call<Snapshot>("PUT", "/api/settings", input),
  resetConfig: () => call<Snapshot>("POST", "/api/reset"),
  applyUpdate: () => call<null>("POST", "/api/update"),
};
