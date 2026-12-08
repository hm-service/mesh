// 审查探针：验证「深链接直接进非网络页时，左侧栏节点数据永远是未知」。
// 用法：node code-reviews/2026-12-08T12-22-55+0800_e1153e/scripts/probe-navrail-deeplink.mjs
// 自起 vite dev（端口 9246），/api/** 就地应答，只读 DOM，不改任何源码。
import { spawn, execFileSync } from "node:child_process";
import { createRequire } from "node:module";
const require = createRequire("file:///S:/local/repos/mesh/client/frontend/package.json");
const { chromium } = require("@playwright/test");

const NOW = Math.floor(Date.now() / 1000);
const snapshot = {
  status: "online", serverUrl: "https://mesh.example.com", pubkey: "ZmFrZQ==",
  hostname: "laptop", hostnameSet: "laptop", configHash: "0123456789abcdef0123456789abcdef",
  corePathUsed: "C:\\core.exe", launcherPath: "C:\\mesh.exe", coreRunning: true, corePid: 4242,
  coreVersion: "2.6.4-8428a89d", coreStartedAt: NOW - 3600, localIp: "10.126.126.10", reachable: true,
  publicIps: ["203.0.113.7"], natTypeUdp: "PortRestricted", natTypeTcp: "Unknown", networkName: "test-net",
  authMode: "credential", credentialExpiry: NOW + 259200, configUpdatedAt: NOW - 7200, encryption: "",
  lastHeartbeat: NOW - 1, controlConnected: true, lastError: "", appVersion: "2026.12.04-1",
  updateState: "", updateVersion: "", updateNotes: "", updateError: "",
  autostartSupported: true, autostartEnabled: true, autostartError: "",
};
const row = (ip, hostname, pathKind, latencyMs) => ({ ip, hostname, pathKind, path: [], pathIncomplete: false, hops: 1, tunnels: ["udp"], natType: "PortRestricted", latencyMs, version: "2.6.4-8428a89d", proxyCidrs: [] });
const dashboard = { snapshot, nodes: [row("10.126.126.10", "laptop", "me", null), row("10.126.126.11", "mini-pc", "direct", 12.5)] };
const services = { hash: "", probedAt: NOW, intervalMs: 5000, timeoutMs: 2000, groups: [] };

const vite = spawn("cmd.exe", ["/c", "pnpm", "dev", "--port", "9246", "--strictPort"], { cwd: process.cwd() + "\\client\\frontend" });
const waitFor = async (url) => { for (let i = 0; i < 120; i += 1) { try { const r = await fetch(url); if (r.ok) return; } catch {} await new Promise((r) => setTimeout(r, 500)); } throw new Error("vite did not start"); };

let browser;
try {
  await waitFor("http://127.0.0.1:9246/");
  browser = await chromium.launch({ channel: "chrome" });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  page.on("console", (m) => console.error("console:", m.type(), m.text()));
  page.on("pageerror", (e) => console.error("pageerror:", e.message));
  const apiCalls = [];
  await page.route("**/api/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (!path.startsWith("/api/")) return route.fallback();
    apiCalls.push(path);
    const body = path === "/api/dashboard" ? dashboard : path === "/api/services" ? services : path === "/api/logs" ? { lines: [] } : snapshot;
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  });
  const readRail = async () => ({
    meta: (await page.locator(".nav .meta").innerText()).trim(),
    networkCount: (await page.locator(".nav .item").first().locator(".cnt").count()) ? (await page.locator(".nav .item").first().locator(".cnt").innerText()).trim() : null,
    status: (await page.locator(".nav .st").innerText()).trim(),
  });

  await page.goto("http://127.0.0.1:9246/admin/runtime");
  await page.waitForTimeout(2500);
  console.error("BODY:", (await page.locator("body").innerText()).slice(0, 400));
  await page.getByRole("heading", { name: "运行信息" }).waitFor();
  await page.waitForTimeout(1500);
  const deepLink = await readRail();

  await page.getByRole("link", { name: "网络" }).click();
  await page.getByRole("heading", { name: "网络" }).waitFor();
  await page.waitForTimeout(1500);
  const afterNetwork = await readRail();

  await page.getByRole("link", { name: "运行信息" }).click();
  await page.waitForTimeout(1500);
  const afterReturn = await readRail();

  console.log(JSON.stringify({ deepLink, afterNetwork, afterReturn, apiCalls }, null, 2));
} finally {
  if (browser) await browser.close();
  try {
    execFileSync("taskkill", ["/PID", String(vite.pid), "/T", "/F"], { stdio: "ignore" });
  } catch {
    vite.kill();
  }
}