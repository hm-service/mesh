import { defineConfig } from "vitest/config";

// 单测只收 src 下的 *.test.ts。e2e/ 是 Playwright 的用例（pnpm test:e2e），vitest 若按
// 默认通配把 *.spec.ts 一起收进来，会因为没有 Playwright 运行时直接报失败。
export default defineConfig({
  test: { include: ["src/**/*.test.ts"] },
});
