import { defineConfig } from "@playwright/test";

// 端到端只验证面板自身：/api/** 全部由 page.route 就地以固定夹具应答，
// 不依赖 .mock/mock-client，也不碰 9250 端口。
// 本机已装 Google Chrome，用 channel 指定它，不下载 Playwright 自带浏览器。
export default defineConfig({
  testDir: "./e2e",
  // 用例之间没有共享状态：每个用例自己起上下文，夹具都在用例内注入。
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  // 本机同时拉起多个 Chrome 很慢（实测 8 个并发启动即 6~11 s），
  // 并发压到 4 并放宽单测时限，避免把机器慢当成面板坏。
  workers: 4,
  timeout: 60_000,
  reporter: [["list"]],
  // 产物留在 e2e/ 下，不往仓库根目录丢文件。
  outputDir: "./e2e/.artifacts",
  use: {
    baseURL: "http://127.0.0.1:9245",
    channel: "chrome",
    viewport: { width: 1440, height: 900 },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  webServer: {
    command: "pnpm dev",
    url: "http://127.0.0.1:9245",
    reuseExistingServer: true,
    timeout: 120_000,
  },
});
