import { createRouter, createWebHistory } from "vue-router";

/** 控制台的三块：设备 / 配置 / 日志。路由名、选中态与页面判断共用这一个类型。 */
export type Page = "device" | "config" | "log";

// 视图由 App 按 route.name 渲染：登录后设备表、分组与发布信息只取一份，切页不再
// 各取一遍，所以这里不挂 RouterView，路由记录也不写 component。路由表只负责
// 「地址 → 路由名」的映射，视图与路由名的对应关系在 App 里。
// children: [] 只是让记录类型合法（vue-router 要求有 component 或子路由），不承载子页面。
const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes: [
    { path: "/", redirect: { name: "device" } },
    { path: "/device", name: "device", children: [] },
    { path: "/config", name: "config", children: [] },
    { path: "/log", name: "log", children: [] },
    // 旧书签与敲错的地址：回设备页，而不是停在空白页。
    { path: "/:pathMatch(.*)*", redirect: { name: "device" } },
  ],
});

export default router;
