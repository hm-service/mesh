// 探针：验证拓扑页在「某个中继跳同时是独立节点、且其父节点与另一条路径不同」时是否重复放置节点。
// 用已构建的 dist 起 vite dev，/api/** 全部由 page.route 就地应答。
import { execFileSync, spawn } from "node:child_process";
import { chromium } from "file:///S:/local/repos/mesh/client/frontend/node_modules/.pnpm/playwright@1.65.2/node_modules/playwright/index.mjs";

const PORT = 9245;
const BASE = `http://127.0.0.1:${PORT}`;
const NOW = Math.floor(Date.now() / 1000);

const snapshot = {
  status: "online", serverUrl: "https://mesh.example.com", pubkey: "ZmFrZQ==",
  hostname: "laptop", hostnameSet: "laptop", configHash: "0123456789abcdef",
  corePathUsed: "/opt/mesh/bin/easytier-core", launcherPath: "/opt/mesh/mesh",
  coreRunning: true, corePid: 1, coreVersion: "2.6.4-8428a89d", coreStartedAt: NOW - 3600,
  localIp: "10.126.126.10", reachable: true, publicIps: ["203.0.113.7"],
  natTypeUdp: "PortRestricted", natTypeTcp: "Unknown", networkName: "test-net",
  authMode: "credential", credentialExpiry: NOW + 86400, configUpdatedAt: NOW - 7200,
  encryption: "", lastHeartbeat: NOW - 1, controlConnected: true, lastError: "",
  appVersion: "2026.12.04-1", updateState: "", updateVersion: "", updateNotes: "", updateError: "",
  autostartSupported: true, autostartEnabled: true, autostartError: "",
};

const row = (over) => ({
  ip: "10.0.0.1", hostname: "", pathKind: "direct", path: [], pathIncomplete: false,
  hops: 1, tunnels: ["udp"], natType: "PortRestricted", latencyMs: 10,
  version: "2.6.4-8428a89d", proxyCidrs: [], ...over,
});

// peer-x 是直连节点；peer-b 的路径是 hop-y -> peer-x -> peer-b。
// peer-x 既是独立节点、又是 peer-b 的中间跳，且父节点从 "" 变成 hop-y。
const nodes = [
  row({ ip: "10.0.0.5", hostname: "peer-x", pathKind: "direct", path: [], latencyMs: 12 }),
  row({ ip: "10.0.0.6", hostname: "peer-b", pathKind: "relay", hops: 3, latencyMs: 40,
    path: [ { ip: "10.0.0.7", hostname: "hop-y" }, { ip: "10.0.0.5", hostname: "peer-x" } ] }),
];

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
  throw new Error("vite dev 没有起来");
}

let browser;
try {
  await waitReady();
  browser = await chromium.launch({ channel: "chrome" });
  const page = await browser.newPage();
  const warnings = [];
  page.on("console", (m) => { if (m.type() === "warning" || m.type() === "error") warnings.push(m.type() + ": " + m.text()); });
  page.on("pageerror", (e) => warnings.push("pageerror: " + e.message));
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (!path.startsWith("/api/")) { await route.fallback(); return; }
    const bodies = {
      "/api/snapshot": snapshot,
      "/api/dashboard": { snapshot, nodes },
      "/api/services": { hash: "", probedAt: 0, intervalMs: 5000, timeoutMs: 2000, groups: [] },
      "/api/logs": [],
      "/api/events": [],
    };
    const body = bodies[path];
    if (body === undefined) { await route.fulfill({ status: 404, body: "{}" }); return; }
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  });
  await page.goto(BASE + "/admin/network");
  await page.getByRole("heading", { name: "网络" }).waitFor();
  await page.getByRole("button", { name: "拓扑" }).click();
  await page.locator("svg g.node").first().waitFor();
  const result = await page.evaluate(() => {
    const groups = [...document.querySelectorAll("svg g.node")].map((el) => {
      const texts = [...el.querySelectorAll("text")].map((t) => t.textContent);
      return texts.join(" | ");
    });
    const edges = [...document.querySelectorAll("svg line.edge")].map((l) => l.getAttribute("x1") + "," + l.getAttribute("y1"));
    return { nodeGroups: groups, edgeCount: edges.length };
  });
  console.log(JSON.stringify({ result, warnings }, null, 2));
} finally {
  if (browser) await browser.close();
  try { execFileSync("taskkill", ["/PID", String(server.pid), "/T", "/F"], { stdio: "ignore" }); } catch {}
}