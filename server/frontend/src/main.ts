import { createApp, watch } from "vue";
import App from "./App.vue";
import router from "./router";
import { language, locale, t } from "./i18n";
import "./style.css";

const app = createApp(App);
app.use(router);

/** 页面标题与 <html lang> 跟着界面语言走：index.html 里的标题只放品牌名兜底。 */
function applyLanguage(): void {
  document.title = t("app.title");
  document.documentElement.lang = locale();
}
applyLanguage();
watch(language, applyLanguage);

// 首屏等路由解析完再挂载：地址栏直接落在 /admin/config 时不会先按设备页渲染一帧。
void router.isReady().then(() => app.mount("#app"));

// 调试入口：排查时可以在控制台里直接拿到根组件实例。
window.__app = { app };
