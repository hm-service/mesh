// 探针：在真实浏览器里读取服务页延迟格子的计算颜色，验证 scoped .lat 是否压掉了全局延迟配色。
// 用已构建的 dist 起 vite preview，/api/** 全部由 page.route 就地应答，不依赖真实客户端。
import { execFileSync, spawn } from "node:child_process";
import { chromium } from "file:///S:/local/repos/mesh/client/frontend/node_modules/.pnpm/playwright@1.65.2/node_modules/playwright/index.mjs";

const PORT = 9245;
const BASE = `http://127.0.0.1:${PORT}`;
const NOW = Math.floor(Date.now() / 1000);

const snapshot = {
  status: "online", serverUrl: "https://mesh.example.com", pubkey: "ZmFrZQ==",
  hostname: "laptop", hostnameSet: "laptop", configHash: "0123456789abcdef0123456789abcdef",
  corePathUsed: "/opt/mesh/bin/easytier-core", launcherPath: "/opt/mesh/mesh",
  coreRunning: true, corePid: 1, coreVersion: "2.6.4-8428a89d", coreStartedAt: NOW - 3600,
  localIp: "10.126.126.10", reachable: true, publicIps: ["203.0.113.7"],
  natTypeUdp: "PortRestricted", natTypeTcp: "Unknown", networkName: "test-net",
  authMode: "credential", credentialExpiry: NOW + 86400, configUpdatedAt: NOW - 7200,
  encryption: "", lastHeartbeat: NOW - 1, controlConnected: true, lastError: "",
  appVersion: "2026.12.04-1", updateState: "", updateVersion: "", updateNotes: "", updateError: "",
  autostartSupported: true, autostartEnabled: true, autostartError: "",
};

const services = {
  hash: "probe", probedAt: NOW, intervalMs: 5000, timeoutMs: 2000,
  groups: [{ category: "probe", items: [
    { id: "fast", name: "fast-online", protocol: "tcp", address: "10.0.0.1:1", action: "copy", state: "online", latencyMs: 12 },
    { id: "slow", name: "slow-online", protocol: "tcp", address: "10.0.0.2:2", action: "copy", state: "online", latencyMs: 200 },
  ] }],
};

const server = spawn(
  "C:\\Users\\me\\AppData\\Roaming\\npm\\pnpm.cmd",
  ["dev", "--port", String(PORT), "--strictPort"],
  { cwd: "S:/local/repos/mesh/client/frontend", shell: true, stdio: "ignore" },
);

async function waitReady() {
  for (let i = 0; i < 120; i += 1) {
    try { const res = await fetch(BASE + "/"); if (res.ok) return; } catch {}
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error("vite preview 没有起来");
}

let browser;
try {
  await waitReady();
  browser = await chromium.launch({ channel: "chrome" });
  const page = await browser.newPage();
  page.on("response", (res) => { if (res.status() >= 400) console.error("http", res.status(), res.url()); });
  page.on("console", (m) => { if (m.type() === "error") console.error("console.error:", m.text()); });
  page.on("pageerror", (e) => console.error("pageerror:", e.message));
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (!path.startsWith("/api/")) { await route.fallback(); return; }
    const bodies = {
      "/api/snapshot": snapshot,
      "/api/dashboard": { snapshot, nodes: [
        { ip: "10.0.0.9", hostname: "peer-fast", pathKind: "direct", path: [], pathIncomplete: false, hops: 1, tunnels: ["udp"], natType: "PortRestricted", latencyMs: 12, version: "2.6.4-8428a89d", proxyCidrs: [] },
      ] },
      "/api/services": services,
      "/api/logs": [],
      "/api/events": [],
    };
    const body = bodies[path];
    if (body === undefined) { await route.fulfill({ status: 404, body: "{}" }); return; }
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  });
  const resp = await page.goto(BASE + "/admin/service");
  console.error("goto status:", resp && resp.status(), "url:", page.url());
  await page.waitForTimeout(3000);
  console.error("body text:", (await page.locator("body").innerText()).slice(0, 300));
  if (!(await page.getByText("fast-online").isVisible().catch(() => false))) {
    console.error("direct goto did not render; navigate from root");
    await page.goto(BASE + "/");
    await page.getByRole("link", { name: "服务" }).click();
  }
  await page.getByText("fast-online").waitFor();
  const result = await page.evaluate(() => {
    const read = (name) => {
      const row = [...document.querySelectorAll(".services .row")].find((el) => el.textContent.includes(name));
      const el = row.querySelector(".lat");
      return { cls: el.className, color: getComputedStyle(el).color, attrs: [...el.attributes].map((a) => a.name) };
    };
    return { fast: read("fast-online"), slow: read("slow-online") };
  });
  await page.getByRole("link", { name: "网络" }).click();
  await page.getByText("peer-fast").waitFor();
  const network = await page.evaluate(() => {
    const el = [...document.querySelectorAll(".nodes .row .lat")][0];
    return { cls: el && el.className, color: el && getComputedStyle(el).color };
  });
  console.log(JSON.stringify({ servicesPage: result, networkPage: network }, null, 2));
} finally {
  if (browser) await browser.close();
  try { execFileSync("taskkill", ["/PID", String(server.pid), "/T", "/F"], { stdio: "ignore" }); } catch {}
}