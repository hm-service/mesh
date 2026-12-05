import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// 产物输出到 frontend/dist，构建时由 crates/panel/src/assets.rs 的 include_dir!
// 直接嵌入二进制（面板不读运行期文件）。
export default defineConfig({
  plugins: [vue()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    // 面板只在现代浏览器里跑，不需要为旧浏览器降级语法。
    target: "chrome120",
  },
  server: {
    port: 9245,
    strictPort: true,
    // dev 时把 /api 转给本机 mock 客户端（.mock/mock-client）。真客户端自己提供接口，
    // 这条代理只在开发期生效，构建产物里不含它。
    proxy: {
      "/api": { target: "http://127.0.0.1:9250", changeOrigin: true },
    },
  },
});
