import { computed, ref, shallowRef, watch } from "vue";
import { bridge, OfflineError } from "./api/bridge";
import { errorMessage } from "./format";
import type { LogLine, NodeRow, ServicesPayload, SettingsInput, Snapshot } from "./api/types";
import { consumeUserMove, navigate, view } from "./router";

// 全局只有这一份状态：各页共用同一个快照，轮询也只有一处。日志页的节奏单独说明
// 见 fetchOnce：快照照样每秒刷新，日志按 LOGS_POLL_MS 取。当前板块不在这里，归路由
// 管（router.ts），这里只跟着它换数据。
const snapshot = shallowRef<Snapshot | null>(null);
// 节点表有两种"没有行"：core 没运行（空数组）与查询失败（null，拓扑未知）。
// 折成同一个 [] 会让"查不出来"被渲染成"一台都没有"，所以原样保留 null。
const nodes = shallowRef<NodeRow[] | null>(null);
const logs = shallowRef<LogLine[]>([]);
// 服务页的清单与探测结果：探测 5 秒一轮，与日志页一样按自己的节奏取。
const services = shallowRef<ServicesPayload | null>(null);
// 两种错误分开：轮询失败每次刷新都会重写，一次性操作（比如点"立即更新"）
// 的结果不应该被下一次成功轮询抹掉。
const pollError = ref("");
const actionError = ref("");
// 安装新版本时进程会退出、面板随之断开，这段时间不该报“后端调用失败”。
const restarting = ref(false);
const banner = computed(() =>
  restarting.value ? "" : actionError.value || pollError.value,
);

export function setActionError(message: string): void {
  actionError.value = message;
}

export function clearActionError(): void {
  actionError.value = "";
}

// 没有本地配置时自动跳到设置页；用户手动切过就不再打扰。
let autoSwitch = true;
// 在途的那一次请求：轮询与手动刷新都经过它，避免两个请求同时改写快照。
let inflight: Promise<void> | null = null;
// 引擎启动后的头一两帧可能还没读出本地配置，连续两次「未配置」才当真，
// 否则每次启动都会闪一下设置页。
let unconfiguredStreak = 0;

// 日志页的拉取间隔。后端给的是进程内存里的最近 200 行（不读文件），5 秒一次足够；
// 数据页的状态与节点仍按全局的 1 秒刷新。
const LOGS_POLL_MS = 5000;
let logsFetchedAt = 0;

// 服务页的拉取间隔：引擎 5 秒探一轮，面板跟着这个节奏取。
const SERVICES_POLL_MS = 5000;
let servicesFetchedAt = 0;

async function fetchOnce(force: boolean): Promise<void> {
  try {
    // 节点表不只是网络页的输入：侧栏的在线数与平均延迟也读它，所以第一次刷新无论
    // 停在哪个板块都要取一次 dashboard；之后只在网络页继续刷新，其余板块显示最近
    // 一次的结果（见 NavRail 的注释）。
    if (view.value === "network" || nodes.value === null) {
      const dashboard = await bridge.dashboard();
      snapshot.value = dashboard.snapshot ?? null;
      nodes.value = dashboard.nodes;
    } else if (view.value === "log") {
      // 日志页：快照照旧每秒刷新（状态位要跟着变），日志按自己的 5 秒节奏取。
      snapshot.value = await bridge.snapshot();
      if (force || Date.now() - logsFetchedAt >= LOGS_POLL_MS) {
        logs.value = (await bridge.logs()) ?? [];
        logsFetchedAt = Date.now();
      }
    } else if (view.value === "service") {
      // 探测 5 秒一轮：切换页面或手动刷新时立即取，其余轮询沿用上一次的结果。
      if (force || Date.now() - servicesFetchedAt >= SERVICES_POLL_MS) {
        services.value = await bridge.services();
        servicesFetchedAt = Date.now();
      }
      snapshot.value = await bridge.snapshot();
    } else {
      snapshot.value = await bridge.snapshot();
    }
    pollError.value = "";
    maybeSwitchToSettings();
  } catch (err) {
    // 面板与客户端断开时数据就停在最后一次成功的值上，文案要说清这一点，
    // 否则界面上那些旧数字看起来仍然是真的。
    pollError.value =
      err instanceof OfflineError
        ? "与客户端的连接中断，下面显示的是最后一次成功获取的数据"
        : "后端调用失败：" + errorMessage(err);
  }
}

/**
 * 拉一次数据。轮询撞上在途请求就并到那一次；手动刷新（`force`）排在它后面
 * 再拉一次——点了「刷新」却因为 busy 什么都没发生，是用户看得见的失败。
 */
export function refresh(force = false): Promise<void> {
  if (restarting.value) return Promise.resolve();
  if (!inflight) {
    inflight = fetchOnce(force).finally(() => {
      inflight = null;
    });
    return inflight;
  }
  if (!force) return inflight;
  return inflight.then(() => refresh(true));
}

// 板块由路由决定（点标签、后退、前进、深链接都只改 view），数据在这里跟着换：
// 日志与服务各有自己的拉取节奏，切过去时立刻拉一次，别等下一个窗口。只有用户自己
// 换的板块才关掉「未配置回设置页」——深链接与程序跳转不算用户的意愿。
watch(view, (next) => {
  if (consumeUserMove()) autoSwitch = false;
  clearActionError();
  void refresh(next === "log" || next === "service");
});

function maybeSwitchToSettings(): void {
  const current = snapshot.value;
  if (!current) return;
  // 设备身份就是本地配置，只有完全没有配置时引擎才报 unconfigured。
  if (current.status !== "unconfigured") {
    unconfiguredStreak = 0;
    autoSwitch = true;
    return;
  }
  unconfiguredStreak += 1;
  if (!autoSwitch || view.value === "config") return;
  // 配置读不出来也立刻回设置页，别让用户对着一个空仪表盘猜原因；
  // 全新安装则等两帧，确认不是启动瞬态。
  if (current.lastError || unconfiguredStreak >= 2) navigate("config", true);
}

export async function saveSettings(input: SettingsInput): Promise<Snapshot> {
  const next = await bridge.saveSettings(input);
  snapshot.value = next;
  autoSwitch = true;
  return next;
}

export async function resetConfig(): Promise<Snapshot> {
  const next = await bridge.resetConfig();
  snapshot.value = next;
  autoSwitch = true;
  return next;
}

// 安装新版本有两条路径：用户在面板点“立即更新”，和下载完自动交接。前者在请求返回
// 之前进程就退出了，所以请求断掉不是失败，而是“正在装”——等新版本把面板拉起来。
export async function applyUpdate(): Promise<void> {
  try {
    await bridge.applyUpdate();
  } catch (err) {
    if (!(err instanceof OfflineError)) throw err;
    await waitForRestart();
  }
}

// 进程退出 → 启动器装包 → 新版本起面板，通常几秒；给到 60 秒。
const RESTART_POLL_MS = 1000;
const RESTART_POLL_LIMIT = 60;

async function waitForRestart(): Promise<void> {
  restarting.value = true;
  actionError.value = "";
  pollError.value = "";
  for (let attempt = 0; attempt < RESTART_POLL_LIMIT; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, RESTART_POLL_MS));
    try {
      await bridge.snapshot();
    } catch {
      // 新版本还没起来，继续等。
      continue;
    }
    location.reload();
    return;
  }
  restarting.value = false;
  setActionError("更新后客户端没有恢复，请从托盘或开始菜单重新打开客户端。");
}

export async function reconnect(): Promise<void> {
  await bridge.reconnect();
  await refresh();
}

/** 侧栏与网络页共用的「重新连接」：失败原因进 banner，按钮旁不再各写一套提示。 */
export async function reconnectAction(): Promise<void> {
  try {
    await reconnect();
  } catch (err) {
    setActionError("重新连接失败: " + errorMessage(err));
  }
}

export function useClient() {
  return { snapshot, nodes, logs, services, banner, restarting, refresh };
}
