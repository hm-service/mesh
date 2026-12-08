import { computed } from "vue";
import { createRouter, createWebHistory, START_LOCATION } from "vue-router";
import type { View } from "./api/types";
import DataView from "./views/DataView.vue";
import LogsView from "./views/LogsView.vue";
import RuntimeView from "./views/RuntimeView.vue";
import ServicesView from "./views/ServicesView.vue";
import SettingsView from "./views/SettingsView.vue";

// 五个板块各一条路由，形状是 /admin/<板块>：/admin/network、/admin/service、
// /admin/log、/admin/runtime、/admin/config，与控制台的 /admin/device 那套地址同形。
// 用 history 而不是 hash：回环服务与 vite 都把非资源路径回给 index.html，路径可以直接
// 刷新、也能从书签进来。板块标识同时是路由名，地址栏、选中态与数据拉取读的是同一个值。
export const TABS: readonly { id: View; label: string }[] = [
  { id: "network", label: "网络" },
  { id: "service", label: "服务" },
  { id: "log", label: "日志" },
  { id: "runtime", label: "运行信息" },
  { id: "config", label: "设置" },
];

const DEFAULT_TAB: View = "network";

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    // 根与 /admin 都落到网络页：托盘用 /admin/ 打开面板，旧书签仍走 /。
    { path: "/", redirect: { name: DEFAULT_TAB } },
    { path: "/admin", redirect: { name: DEFAULT_TAB } },
    { path: "/admin/network", name: "network", component: DataView },
    { path: "/admin/service", name: "service", component: ServicesView },
    { path: "/admin/log", name: "log", component: LogsView },
    { path: "/admin/runtime", name: "runtime", component: RuntimeView },
    { path: "/admin/config", name: "config", component: SettingsView },
    // 旧书签与敲错的地址：回默认板块，而不是停在空白页。
    { path: "/:pathMatch(.*)*", redirect: { name: DEFAULT_TAB } },
  ],
});

const ids = new Set<string>(TABS.map((tab) => tab.id));

// 哪些板块变化算「用户自己换的」：点标签、后退前进、手改地址栏都算；程序自己发起的
// 跳转（未配置时回设置页）不算。判据只影响「回设置页」要不要再打扰用户，见 client.ts。
let userMoved = false;
let programmatic = false;

router.afterEach((_to, from) => {
  // 首屏来自地址栏（可能是深链接），不是用户动作。
  if (from === START_LOCATION) return;
  if (!programmatic) userMoved = true;
});

/** 读一次并清掉「用户换过板块」这个标记。 */
export function consumeUserMove(): boolean {
  const moved = userMoved;
  userMoved = false;
  return moved;
}

/** 当前板块：路由是唯一来源，页面渲染与数据拉取都跟着它。 */
export const view = computed<View>(() => {
  const name = router.currentRoute.value.name;
  return typeof name === "string" && ids.has(name) ? (name as View) : DEFAULT_TAB;
});

/**
 * 切到某个板块。`replace` 用于程序自己发起的跳转（没有本地配置时回设置页）：这类跳转
 * 不该在后退历史里留一步，否则用户按一次后退又被弹回来。
 */
export function navigate(next: View, replace = false): void {
  programmatic = true;
  void (replace ? router.replace({ name: next }) : router.push({ name: next })).finally(() => {
    programmatic = false;
  });
}
