import { test as base, expect } from "@playwright/test";
import type { Route } from "@playwright/test";
import type { Dashboard, LogLine, NodeRow, ServicesPayload, Snapshot } from "../src/api/types";

// 面板的全部数据都走 /api/**。这里给出与 src/api/types.ts 一一对应的固定夹具：
// 字段缺失或类型不对时页面会当场报错，所以夹具本身就在校验契约。

const NOW = Math.floor(Date.now() / 1000);
const DAY = 86_400;

export const snapshot: Snapshot = {
  status: "online",
  serverUrl: "https://mesh.example.com",
  pubkey: "ZmFrZS1wdWJsaWMta2V5LWZvci1lMmU=",
  hostname: "laptop",
  hostnameSet: "laptop",
  configHash: "0123456789abcdef0123456789abcdef",
  corePathUsed: "C:\\Program Files\\hiromuraki\\mesh\\bin\\alice\\easytier-core.exe",
  launcherPath: "C:\\Program Files\\hiromuraki\\mesh\\mesh.exe",
  coreRunning: true,
  corePid: 4242,
  coreVersion: "2.6.4-8428a89d",
  coreStartedAt: NOW - 3600,
  localIp: "10.126.126.10",
  reachable: true,
  publicIps: ["203.0.113.7"],
  natTypeUdp: "PortRestricted",
  natTypeTcp: "Unknown",
  networkName: "test-net",
  authMode: "credential",
  credentialExpiry: NOW + 3 * DAY,
  configUpdatedAt: NOW - 7200,
  encryption: "",
  lastHeartbeat: NOW - 1,
  controlConnected: true,
  lastError: "",
  appVersion: "2026.12.04-1",
  updateState: "",
  updateVersion: "",
  updateNotes: "",
  updateError: "",
  autostartSupported: true,
  autostartEnabled: true,
  autostartError: "",
};

// 节点表：本机一行、直连一行、中继一行。指标行据此得出 2 台在线、1 直连、1 中继。
const localRow: NodeRow = {
  ip: "10.126.126.10",
  hostname: "laptop",
  pathKind: "me",
  path: [],
  pathIncomplete: false,
  hops: 0,
  tunnels: ["udp"],
  natType: "PortRestricted",
  latencyMs: null,
  version: "2.6.4-8428a89d",
  proxyCidrs: [],
};

const directRow: NodeRow = {
  ip: "10.126.126.11",
  hostname: "mini-pc",
  pathKind: "direct",
  path: [],
  pathIncomplete: false,
  hops: 1,
  tunnels: ["udp"],
  natType: "PortRestricted",
  latencyMs: 12.5,
  version: "2.6.4-8428a89d",
  proxyCidrs: ["10.126.126.0/24"],
};

const relayRow: NodeRow = {
  ip: "10.126.126.13",
  hostname: "晴空的主电脑",
  pathKind: "relay",
  path: [{ ip: "10.126.126.11", hostname: "mini-pc" }],
  pathIncomplete: false,
  hops: 2,
  tunnels: ["udp"],
  natType: "Symmetric",
  latencyMs: 87.25,
  version: "2.6.4-8428a89d",
  proxyCidrs: [],
};

export const dashboard: Dashboard = {
  snapshot,
  nodes: [localRow, directRow, relayRow],
};

/** 探测时刻按请求时的时间给：记录成常量的话，测试跑久了结论行会显示「没有新结果」。 */
export function servicesPayload(): ServicesPayload {
  return {
    hash: "e2e-fixture",
    probedAt: Math.floor(Date.now() / 1000),
    intervalMs: 5000,
    timeoutMs: 2000,
    groups: [
      {
        category: "游戏",
        items: [
          {
            id: "minecraft",
            name: "Minecraft",
            protocol: "tcp",
            address: "10.126.126.11:25565",
            action: "copy",
            state: "online",
            latencyMs: 12,
          },
          {
            id: "panel",
            name: "管理面板",
            protocol: "http",
            address: "https://mesh.example.com",
            action: "open",
            state: "online",
            statusCode: 200,
            latencyMs: 24,
          },
        ],
      },
    ],
  };
}

export const logs: LogLine[] = [
  { time: "12:00:00", source: "app", text: "面板已就绪" },
  { time: "12:00:01", source: "core", text: "listeners 已就绪" },
  { time: "12:00:02", source: "app", text: "WARN 心跳重试", count: 3 },
];

function json(route: Route, body: unknown): Promise<void> {
  return route.fulfill({
    status: 200,
    contentType: "application/json",
    body: JSON.stringify(body),
  });
}

// 路径 → 响应体。请求方法只在 PUT /api/settings 上有区别。
const ENDPOINTS: Record<string, () => unknown> = {
  "/api/snapshot": () => snapshot,
  "/api/dashboard": () => dashboard,
  "/api/services": () => servicesPayload(),
  "/api/logs": () => logs,
  "/api/reconnect": () => null,
  "/api/update": () => null,
};

async function handleApi(route: Route): Promise<void> {
  const request = route.request();
  const path = new URL(request.url()).pathname;
  if (path === "/api/settings" && request.method() === "PUT") {
    await json(route, snapshot);
    return;
  }
  if (path === "/api/reset") {
    await json(route, snapshot);
    return;
  }
  const make = ENDPOINTS[path];
  if (!make) {
    await route.fulfill({
      status: 404,
      contentType: "application/json",
      body: JSON.stringify({ error: "e2e 夹具未覆盖 " + path }),
    });
    return;
  }
  await json(route, make());
}

export const test = base.extend<{ consoleErrors: string[] }>({
  // 每个用例都先装好接口夹具，页面不依赖 .mock/mock-client 与本机 9250 端口。
  page: async ({ page }, use) => {
    await page.route("**/api/**", async (route) => {
      // 这个 glob 会顺带匹配 /src/api/bridge.ts 这类源码模块；
      // 非接口请求交回网络，否则面板自己的模块加载会被拦成 404。
      const path = new URL(route.request().url()).pathname;
      if (!path.startsWith("/api/")) {
        await route.fallback();
        return;
      }
      await handleApi(route);
    });
    await use(page);
  },
  // 页面不许出现未捕获错误：测试结束时统一断言。
  consoleErrors: [
    async ({ page }, use) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push("pageerror: " + error.message));
      page.on("console", (message) => {
        if (message.type() === "error") errors.push("console.error: " + message.text());
      });
      await use(errors);
      expect(errors, "控制台不应出现未捕获错误").toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
