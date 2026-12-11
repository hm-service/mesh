import type { DeviceSummary, NodeIdentity } from "./api";
import { locale, t } from "./i18n";

/** 拦截最常见的一类配置错误：把网段当成节点地址填进 ipv4。 */
export function validateToml(text: string): string | null {
  const match = /^\s*ipv4\s*=\s*"([^"]*)"/m.exec(text);
  if (!match || match[1] === undefined) return null;
  const ip = match[1].split("/")[0]?.trim() ?? "";
  const parts = ip.split(".");
  if (parts.length === 4 && parts[3] === "0") {
    return t("format.network_address_warning");
  }
  return null;
}

/** 连接状态是两件事的合成：控制面（心跳）与节点（core 报的连通状态）。 */
export type ConnectionState = "full" | "uncertain" | "partial" | "offline";

/**
 * 心跳走公网，节点断了它照样通，所以两者要分开看再合并成一个指示：
 *
 * - `full`：心跳在，core 说连上了节点；
 * - `uncertain`：心跳在，但那一刻查不到 core（没起来、RPC 超时、或没上报）。
 *   这是「不知道」，既不能算通也不能算不通；
 * - `partial`：心跳在，core 明确说没连上；
 * - `offline`：心跳不在。此时 core 的观测已经过期，一律算离线。
 */
export function connectionState(device: DeviceSummary): ConnectionState {
  if (device.status !== "online") return "offline";
  const reachable = device.runtime?.reachable;
  if (reachable === true) return "full";
  if (reachable === false) return "partial";
  return "uncertain";
}

export function connectionText(state: ConnectionState): string {
  if (state === "full") return t("format.connection_full");
  if (state === "uncertain") return t("format.connection_uncertain");
  if (state === "partial") return t("format.connection_partial");
  return t("format.connection_offline");
}

/** 状态灯统一用共享原语 .lamp：整机四档对应 full / half / none / 默认灰。 */
export function connectionDotClass(state: ConnectionState): string {
  if (state === "full") return "lamp full";
  if (state === "uncertain") return "lamp half";
  if (state === "partial") return "lamp none";
  return "lamp";
}

/**
 * connectionHint 是悬浮提示：三色只说明合成结果，具体是哪一半不通要在这里讲清。
 * seen 是「最后心跳」那句相对时间的文本，由调用方算好传进来。
 */
export function connectionHint(device: DeviceSummary, seen: string): string {
  const state = connectionState(device);
  const control =
    device.status === "online"
      ? t("format.hint_control_online")
      : t("format.hint_control_offline", { seen });
  if (state === "offline") return control + "\n" + t("format.hint_node_expired");
  const reachable = device.runtime?.reachable;
  if (reachable === true) return control + "\n" + t("format.hint_node_reachable");
  if (reachable === false) return control + "\n" + t("format.hint_node_unreachable");
  return control + "\n" + t("format.hint_node_unknown");
}

/**
 * mesh 单项状态：core 自己报的连通状态，用于详情页把两半拆开看。
 *
 * 离线设备一律算未知：runtime 是最后一次心跳带上来的观测，设备掉线之后没有任何
 * 一方会撤回它，照着显示就会出现「离线 · mesh 通」这种自相矛盾的样子。
 */
export function meshText(device: DeviceSummary): string {
  if (device.status !== "online") return t("format.mesh_unknown");
  const ready = device.runtime?.reachable;
  if (ready === undefined) return t("format.mesh_unknown");
  return ready ? t("format.mesh_reachable") : t("format.mesh_unreachable");
}

export function meshDotClass(device: DeviceSummary): string {
  if (device.status !== "online") return "lamp";
  const ready = device.runtime?.reachable;
  if (ready === undefined) return "lamp";
  return ready ? "lamp full" : "lamp none";
}

/** coreText 描述 core 进程本身：进程活着不代表连上了。离线设备同样是「不知道」。 */
export function coreText(device: DeviceSummary): string {
  if (device.status !== "online") return t("format.core_unknown");
  const running = device.runtime?.coreRunning;
  if (running === undefined) return t("format.core_unknown");
  return running ? t("format.core_running") : t("format.core_stopped");
}

/** meshAddress 是列表里显示的地址：DHCP 分配时显示 DHCP，固定地址去掉前缀长度。 */
export function meshAddress(device: DeviceSummary): string {
  if (device.dhcp) return "DHCP";
  return stripPrefix(device.ipv4) || "—";
}

export function fixedAddress(device: DeviceSummary): string {
  if (device.dhcp) return t("format.dhcp_assigned");
  return device.ipv4 || "—";
}

function stripPrefix(addr: string): string {
  const slash = addr.indexOf("/");
  return slash === -1 ? addr : addr.slice(0, slash);
}

/** identityText 区分三种状态：正式节点、凭据节点，以及配置解析不了（空串）。 */
export function identityText(identity: NodeIdentity | ""): string {
  if (identity === "") return t("format.identity_unknown");
  return identity === "formal" ? t("format.identity_formal") : t("format.identity_credential");
}

export function configStateText(value: string): string {
  return value === "current" ? t("format.config_current") : t("format.config_stale");
}

export function configStateClass(value: string): string {
  return value === "current" ? "state current" : "state stale";
}

/** appStateLabel 只在有新版本可更新时给文案；没有发布或已同步时为空。 */
export function appStateLabel(device: DeviceSummary): string {
  if (!device.appVersion || device.appState === "current") return "";
  return t("format.app_stale");
}

export function appStateClass(device: DeviceSummary): string {
  return device.appState === "current" ? "state current" : "state update";
}

export function relTime(sec: number, now: number): string {
  const diff = Math.max(0, now - sec);
  if (diff < 60) return t("format.seconds_ago", [diff]);
  if (diff < 3600) return t("format.minutes_ago", [Math.floor(diff / 60)]);
  if (diff < 86400) return t("format.hours_ago", [Math.floor(diff / 3600)]);
  return t("format.days_ago", [Math.floor(diff / 86400)]);
}

export function absTime(sec: number): string {
  if (!sec) return "—";
  return new Date(sec * 1000).toLocaleString(locale(), { hour12: false });
}
