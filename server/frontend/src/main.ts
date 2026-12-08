import { createApp } from "vue";
import App from "./App.vue";
import router from "./router";
import "./style.css";

const app = createApp(App);
app.use(router);

// 首屏等路由解析完再挂载：地址栏直接落在 /admin/config 时不会先按设备页渲染一帧。
void router.isReady().then(() => app.mount("#app"));

// 调试入口：排查时可以在控制台里直接拿到根组件实例。
window.__app = { app };
