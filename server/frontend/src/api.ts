// 控制台的 HTTP 客户端：请求路径与响应字段直接对应 contract/admin-api.md。
import { t } from "./i18n";
export type NodeIdentity = "formal" | "credential";

export interface DeviceSummary {
  id: string;
  name: string;
  hostname: string;
  status: "online" | "offline";
  configHash: string;
  lastConfigHash: string;
  lastAppVersion: string;
  configState: "current" | "stale";
  appState: "current" | "stale";
  appVersion: string;
  lastPlatform: string;
  groupId: number;
  position: number;
  createdAt: number;
  lastSeenAt: number;
  /** identity 由配置里有没有 network_secret 派生：正式节点不用凭据。配置解析失败时为空串。 */
  identity: NodeIdentity | "";
  /** configError 是配置解析失败的原因；非空时 identity 为空串、ipv4 为空、dhcp 为 false。 */
  configError?: string;
  /** ipv4 是配置里写的固定 mesh 地址（可能带前缀长度）；空表示没写。 */
  ipv4: string;
  /** dhcp = true 时 core 忽略 ipv4，地址由网络分配。 */
  dhcp: boolean;
  /** autoUpdate 是设备级覆盖：null 跟随发布包，true 强制自动，false 强制手动。 */
  autoUpdate: boolean | null;
  /** runtime 是最近一次心跳的运行时观测；从没上报过的设备是 null。 */
  runtime: RuntimeReport | null;
}

/** RuntimeReport 是设备最近一次心跳带上来的观测：心跳通不等于 mesh 通。 */
export interface RuntimeReport {
  /** core 进程在跑；缺省表示这台设备不上报这一项（老客户端）。 */
  coreRunning?: boolean;
  /** 探测点连得上（端到端实测）；缺省表示这台设备没配探测点。 */
  reachable?: boolean;
}

/** CredentialTimes 是最新一张凭据的可见部分：只有时间，没有私钥。 */
export interface CredentialTimes {
  issuedAt: number;
  expiresAt: number;
}

/** GroupView 是设备分组：position 决定分组在控制台里的先后。 */
export interface GroupView {
  id: number;
  name: string;
  position: number;
}

/** DevicePlacement 是一次拖拽结束后某台设备的新归属与新位置。 */
export interface DevicePlacement {
  id: string;
  groupId: number;
  position: number;
}

export interface DeviceDetail extends DeviceSummary {
  /** 槽位认的那把 Ed25519 公钥（标准 base64）：设备靠它登记，也靠它解封凭据。 */
  pubkey: string;
  configToml: string;
  lastIp: string;
  credential: CredentialTimes | null;
}

/** ReleaseView 是某个平台已发布的两个更新包：客户端包与启动器。 */
export interface ReleaseView {
  platform: string;
  appVersion: string;
  appUrl: string;
  appSha256: string;
  /** 离线发布私钥对「client 槽位」那段五行文本的签名（128 位十六进制）。 */
  appSignature: string;
  appNotes: string;
  /** autoUpdate 跟着客户端包走：true 时客户端收到这个版本会自己装。 */
  autoUpdate: boolean;
  launcherVersion: string;
  launcherUrl: string;
  launcherSha256: string;
  /** 启动器槽位的发布签名，格式同上，槽位是 launcher。 */
  launcherSignature: string;
}

/** ReleasePublish 是一次发布要写的槽位；启动器的版本号与地址必须成对给出。 */
export interface ReleasePublish {
  platform?: string;
  /** 客户端包的版本号不从请求里给：服务端从包内 version.json 读出。 */
  appUrl?: string;
  /** 必填：服务端下载并算完摘要之后用它验签，验不过整单 400。 */
  appSignature?: string;
  appNotes?: string;
  /** 只随客户端包一起给出，省略即 false（手动安装）。 */
  autoUpdate?: boolean;
  /** 启动器版本号不从请求里给：服务端从二进制里的版本标记读出。 */
  launcherUrl?: string;
  launcherSignature?: string;
}

/** TemplatePayload 是默认模板原文（占位符还在）。占位符怎么变成表单、默认值
 * 怎么算都是前端的事，见 template.ts。 */
export interface TemplatePayload {
  template: string;
}

/** ServiceView 是服务清单里的一条服务（contract/server.md「服务清单」）。 */
export interface ServiceView {
  id: string;
  name: string;
  protocol: "tcp" | "a2s" | "quake3" | "http";
  /** tcp/a2s/quake3 是 host:port，http 是完整 URL。 */
  address: string;
  /** 地址被点击时做什么：复制到剪贴板或交给浏览器打开。 */
  action: "copy" | "open";
}

/** ServiceGroupView 是清单里的一组服务：分类名与组内条目，数组顺序即展示顺序。 */
export interface ServiceGroupView {
  category: string;
  services: ServiceView[];
}

/** ServicesPayload 是 GET/PUT /api/admin/services 的响应：整份清单与它的 hash。 */
export interface ServicesPayload {
  hash: string;
  groups: ServiceGroupView[];
}

/** ReleasesPayload 是管理端看到的全部平台发布状态。默认模板不是发布工件，
 * 它有独立的读写路由（api.template / api.saveTemplate）。 */
export interface ReleasesPayload {
  releases: ReleaseView[];
}

/** LogsPayload 是 GET /api/admin/logs 的响应：原始 slog JSON 行，从旧到新。 */
export interface LogsPayload {
  lines: string[];
}

/** The bearer credential lives in sessionStorage: gone when the tab closes. */
const CREDENTIAL_KEY = "mesh_credential";

function credential(): string {
  return sessionStorage.getItem(CREDENTIAL_KEY) ?? "";
}

function clearCredential(): void {
  sessionStorage.removeItem(CREDENTIAL_KEY);
}

function authHeaders(): Record<string, string> {
  const token = credential();
  return token ? { Authorization: "Bearer " + token } : {};
}

export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, code: string) {
    super(describe(status, code));
    this.status = status;
  }
}

function describe(status: number, code: string): string {
  if (status === 401) return t("api.login_expired");
  if (code === "device_limit") return t("api.device_limit");
  if (code === "pubkey_in_use") return t("api.pubkey_in_use");
  if (code === "invalid_token") return t("api.invalid_token");
  if (code === "not_found") return t("api.not_found");
  if (code === "group_not_found") return t("api.group_not_found");
  if (code === "formal_node") return t("api.formal_node");
  if (code === "credential_channel_unconfigured") return t("api.credential_channel_unconfigured");
  if (code === "busy") return t("api.busy");
  if (status === 400) return t("api.bad_request");
  return t("api.failed", { status });
}

/**
 * errorFrom turns a non-2xx response into an ApiError, preferring the server text.
 * 401 只转成错误，不动凭证：是不是当前会话已经失效由持有会话代次的调用方判定，
 * 清凭证统一在 App.vue 的 endSession 里做。
 */
async function errorFrom(res: Response): Promise<ApiError> {
  if (res.status === 401) {
    return new ApiError(401, "unauthorized");
  }
  const text = await res.text();
  let code = "";
  let detail = "";
  try {
    const payload = JSON.parse(text) as { code?: string; detail?: string };
    code = payload.code ?? "";
    detail = payload.detail ?? "";
  } catch {
    // 非 JSON 的错误页：保留状态码文案。
  }
  const error = new ApiError(res.status, code);
  if (detail) error.message = detail;
  return error;
}

async function decode<T>(res: Response): Promise<T> {
  if (!res.ok) throw await errorFrom(res);
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

async function jsonRequest<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = authHeaders();
  const init: RequestInit = { method, headers };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  return decode<T>(await fetch(path, init));
}

/** 设置类请求的响应体固定是 ReleasesPayload，错误走同一套解析。 */
async function releasesRequest(path: string, init: RequestInit): Promise<ReleasesPayload> {
  const headers = new Headers(init.headers);
  for (const [name, value] of Object.entries(authHeaders())) headers.set(name, value);
  return decode<ReleasesPayload>(await fetch(path, { ...init, headers }));
}

export const api = {
  async auth(token: string): Promise<void> {
    const res = await fetch("/api/auth", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ token }),
    });
    if (res.status === 401) throw new ApiError(401, "invalid_token");
    if (!res.ok) throw new ApiError(res.status, "");
    const issued = (await res.json()) as { accessToken: string };
    sessionStorage.setItem(CREDENTIAL_KEY, issued.accessToken);
  },
  logout(): void {
    clearCredential();
  },
  listDevices(): Promise<DeviceSummary[]> {
    return jsonRequest<DeviceSummary[]>("GET", "/api/admin/devices");
  },
  getDevice(id: string): Promise<DeviceDetail> {
    return jsonRequest<DeviceDetail>("GET", "/api/admin/devices/" + encodeURIComponent(id));
  },
  createDevice(
    name: string,
    configToml: string,
    pubkey: string,
  ): Promise<{ id: string; ipv4?: string }> {
    return jsonRequest<{ id: string; ipv4?: string }>("POST", "/api/admin/devices", {
      name,
      configToml,
      pubkey,
    });
  },
  /**
   * autoUpdate 是三态覆盖，undefined 表示这次请求不带它（不改这一列）：
   * null 恢复跟随发布包，true/false 强制。
   */
  updateDevice(
    id: string,
    name: string,
    configToml: string,
    autoUpdate?: boolean | null,
  ): Promise<{ configHash: string }> {
    const body: Record<string, unknown> = { name, configToml: configToml };
    if (autoUpdate !== undefined) body.autoUpdate = autoUpdate;
    return jsonRequest<{ configHash: string }>(
      "PUT",
      "/api/admin/devices/" + encodeURIComponent(id),
      body,
    );
  },
  deleteDevice(id: string): Promise<void> {
    return jsonRequest<void>("DELETE", "/api/admin/devices/" + encodeURIComponent(id));
  },
  /**
   * 换钥匙：把槽位指到另一把公钥。旧钥匙立即失效，旧身份的凭据被撤销，槽位等待
   * 新客户端连接——用于机器重装、私钥文件丢失。
   */
  rebindKey(id: string, pubkey: string): Promise<void> {
    return jsonRequest<void>("POST", "/api/admin/devices/" + encodeURIComponent(id) + "/pubkey", {
      pubkey,
    });
  },
  /**
   * 轮换凭据：服务端签发一张并把 id 记在设备名下，私钥只回给这一次请求。
   * 控制台不保存也不显示它，所以这里把响应丢掉。
   */
  async rotateCredential(id: string): Promise<void> {
    await jsonRequest<unknown>(
      "POST",
      "/api/admin/devices/" + encodeURIComponent(id) + "/credential",
    );
  },
  saveLayout(devices: DevicePlacement[]): Promise<void> {
    return jsonRequest<void>("PUT", "/api/admin/layout", { devices });
  },
  listGroups(): Promise<GroupView[]> {
    return jsonRequest<GroupView[]>("GET", "/api/admin/groups");
  },
  createGroup(name: string): Promise<GroupView> {
    return jsonRequest<GroupView>("POST", "/api/admin/groups", { name });
  },
  updateGroup(id: number, patch: { name?: string; position?: number }): Promise<GroupView> {
    return jsonRequest<GroupView>("PUT", "/api/admin/groups/" + id, patch);
  },
  deleteGroup(id: number): Promise<void> {
    return jsonRequest<void>("DELETE", "/api/admin/groups/" + id);
  },
  template(): Promise<TemplatePayload> {
    return jsonRequest<TemplatePayload>("GET", "/api/admin/template");
  },
  /** 保存默认模板；响应是保存之后生效的那一份（空白值回落到内置模板）。 */
  saveTemplate(template: string): Promise<TemplatePayload> {
    return jsonRequest<TemplatePayload>("PUT", "/api/admin/template", { template });
  },
  services(): Promise<ServicesPayload> {
    return jsonRequest<ServicesPayload>("GET", "/api/admin/services");
  },
  /** 保存整份清单；空数组删除文件，回「没有清单」。响应是保存之后生效的那一份。 */
  saveServices(groups: ServiceGroupView[]): Promise<ServicesPayload> {
    return jsonRequest<ServicesPayload>("PUT", "/api/admin/services", { groups });
  },
  getReleases(): Promise<ReleasesPayload> {
    return releasesRequest("/api/admin/releases", { method: "GET" });
  },
  publishRelease(fields: ReleasePublish): Promise<ReleasesPayload> {
    return releasesRequest("/api/admin/releases", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(fields),
    });
  },
  /** slot 不带时清掉该平台的两个槽位，带 "launcher" 时只清启动器。 */
  deleteRelease(platform: string, slot?: "launcher"): Promise<ReleasesPayload> {
    const query = slot ? "?slot=" + slot : "";
    return releasesRequest("/api/admin/releases/" + platform + query, { method: "DELETE" });
  },
  /** limit 是尾部行数，1–500；省略时服务端用 200。 */
  listLogs(limit = 200): Promise<LogsPayload> {
    return jsonRequest<LogsPayload>("GET", "/api/admin/logs?limit=" + limit);
  },
};
