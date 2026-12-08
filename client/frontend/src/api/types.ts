// 与 Rust 侧 engine 发出的 JSON 一一对应（见 crates/engine/src/views.rs）。

/** 面板板块。路由路径就是 "/admin/" + 这个值（见 router.ts）。 */
export type View = "network" | "service" | "log" | "runtime" | "config";

/** ServiceItem 是清单里的一条服务与它这一轮探测的结果（contract/client.md「服务探测」）。 */
export interface ServiceItem {
  id: string;
  name: string;
  /** tcp / a2s / quake3 / http。 */
  protocol: string;
  address: string;
  /** 地址被点击时做什么：复制到剪贴板或交给浏览器打开。 */
  action: "copy" | "open";
  /** online / unexpected / offline / probing。 */
  state: "online" | "unexpected" | "offline" | "probing";
  /** 仅 http 且收到响应时有值。 */
  statusCode?: number;
  /** 探测成功时的往返毫秒数。 */
  latencyMs?: number;
}

/** ServiceGroup 是清单里的一组服务：分类名与这一轮的结果。 */
export interface ServiceGroup {
  category: string;
  items: ServiceItem[];
}

/** ServicesPayload 是 GET /api/services：整份清单与本机探测结果。 */
export interface ServicesPayload {
  /** 当前清单的 hash；没有清单时为空串。 */
  hash: string;
  /** 最近一轮完成的时刻（unix 秒）；还没探测过为 0。 */
  probedAt: number;
  intervalMs: number;
  timeoutMs: number;
  /** 分组顺序与下发的清单一致。 */
  groups: ServiceGroup[];
}

export type Status = "unconfigured" | "connecting" | "online" | "degraded" | "error";

/** `retrying` 是「试过、失败、但下一拍心跳还会再试」；`error` 是停手等人处理。 */
export type UpdateState = "" | "downloading" | "ready" | "retrying" | "error";

export interface Snapshot {
  status: Status | "";
  serverUrl: string;
  /** 本机设备公钥（标准 base64）：填进控制台「新建设备」的就是它。 */
  pubkey: string;
  hostname: string;
  hostnameSet: string;
  configHash: string;
  corePathUsed: string;
  /** 安装根里的启动器路径（mesh / mesh.exe）：开机自启注册的目标就是它。 */
  launcherPath: string;
  coreRunning: boolean;
  corePid: number;
  coreVersion: string;
  /** 本代 core 拉起的时间（unix 秒），0 表示还没起来。 */
  coreStartedAt: number;
  localIp: string;
  /** mesh 通不通：最近一次心跳按控制面下发的探测点实测的结果。缺失表示还不知道。 */
  reachable?: boolean;
  /** STUN 探测到的公网出口地址，core 还没探完时为空数组。 */
  publicIps: string[];
  /** core 判定的 NAT 类型（Unknown、PortRestricted、Symmetric…）。 */
  natTypeUdp: string;
  natTypeTcp: string;
  networkName: string;
  /** 认证方式："formal" 节点私钥、"credential" 凭据，空表示还没有身份。 */
  authMode: string;
  /** 凭据过期时刻（unix 秒）；正式节点与还没记录的都是 0。 */
  credentialExpiry: number;
  /** config.toml 的修改时间（unix 秒），0 表示没有配置。 */
  configUpdatedAt: number;
  /** 配置里的加密算法原文，空表示配置没写这一项。 */
  encryption: string;
  lastHeartbeat: number;
  /** 与主控平面通了没有：true 已连接、false 试过但失败，缺失表示还没有结果。 */
  controlConnected?: boolean;
  /** 控制面最近一次拒绝、或本机最近一次错误的原因原文；空表示当前没有错误。 */
  lastError: string;
  appVersion: string;
  updateState: UpdateState;
  updateVersion: string;
  updateNotes: string;
  updateError: string;
  /** 当前平台是否由客户端管理开机自启；非 Windows 为 false（自启归服务管理器）。 */
  autostartSupported: boolean;
  /** 开机自启任务此刻存不存在。启动时注册、从托盘退出时注销，界面只展示。 */
  autostartEnabled: boolean;
  /** 启动时注册失败的原因；空串表示已注册（或这个平台由服务管理器管）。 */
  autostartError: string;
}

/** Hop 是路由路径上的一个中间节点。 */
export interface Hop {
  ip: string;
  hostname: string;
}

export interface NodeRow {
  ip: string;
  hostname: string;
  /** `me` / `direct` / `relay`，界面按它取标签与颜色。 */
  pathKind: string;
  /** 从本机到该节点途经的中间节点，按顺序排列，不含目标自身；直连为空。 */
  path: Hop[];
  /**
   * `path` 是否只走到了半路：路由表成环或下一跳不在表里时推不出整条链路，
   * 此时 `path` 是已经走到的那一段，不能当成完整路径展示。
   */
  pathIncomplete: boolean;
  hops: number;
  /** 本行用到的隧道协议，已去重排序；本机那一行是整张网的聚合。 */
  tunnels: string[];
  /** `ListRoute` 给的原值，可能是空串。 */
  natType: string;
  /** 到该节点的延迟（毫秒）；null 表示未知。 */
  latencyMs: number | null;
  /** core 上报的完整版本串；截取发行号由前端做。 */
  version: string;
  proxyCidrs: string[];
}

export interface Dashboard {
  snapshot: Snapshot | null;
  nodes: NodeRow[] | null;
}

export interface LogLine {
  time: string;
  source: string;
  text: string;
  /** 后端把相邻的相同行合并后，这里是被合并掉的条数；1 表示只有一条。 */
  count?: number;
}

export interface SettingsInput {
  serverUrl: string;
  hostname: string;
}
