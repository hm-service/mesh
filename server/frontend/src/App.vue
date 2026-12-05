<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { api, ApiError, type DeviceSummary, type GroupView, type ReleasesPayload } from "./api";
import { Sequence } from "./sequence";
import type { Page } from "./router";
import BrandMark from "./components/BrandMark.vue";
import ConfirmDialog from "./components/ConfirmDialog.vue";
import DevicesView from "./components/DevicesView.vue";
import LoginView from "./components/LoginView.vue";
import LogsView from "./components/LogsView.vue";
import NewDeviceDialog from "./components/NewDeviceDialog.vue";
import SettingsView from "./components/SettingsView.vue";
import ToastHost, { type Toast } from "./components/ToastHost.vue";

/** 设置页的三个子项：垂直 tab 在设置页内部切换，离开再回来保持原位。 */
type SettingsPanel = "template" | "services" | "updates";

const POLL_MS = 5000;

const route = useRoute();
const router = useRouter();
/** 当前板块只由地址决定：路由只负责「地址 → 路由名」，视图在这里按名字渲染，
 *  路由记录里没有 component。错写或旧地址回设备页。 */
const page = computed<Page>(() => {
  const name = route.name;
  return name === "config" || name === "log" ? name : "device";
});
/** 窄屏菜单是否展开；桌面端顶栏 tab 常驻，这个状态不用。 */
const navOpen = ref(false);
const settingsPanel = ref<SettingsPanel>("template");
const authed = ref(false);
const devices = ref<DeviceSummary[]>([]);
const groups = ref<GroupView[]>([]);
const releases = ref<ReleasesPayload | null>(null);
const showNew = ref(false);
const toast = ref<Toast | null>(null);
const loginError = ref("");
const loginBusy = ref(false);
const settingsView = ref<InstanceType<typeof SettingsView> | null>(null);
/** 切走设置页时若还有未保存的草稿，先停在这里等确认；值是用户原本要去的板块。 */
const pendingPage = ref<Page | null>(null);

let pollTimer: number | undefined;
let toastTimer: number | undefined;
// 会话代次：提交登录与结束会话各递增一次。请求记下发出时的代次，只有当前代次的
// 响应才写界面，换会话前后在途的请求一律丢弃。轮询因此不串行：串行只防同一会话内的
// 重叠，挡不住旧会话的响应落到新会话上。
const session = new Sequence();
// 设备列表的请求代次：同一会话里轮询、手工刷新与新建设备后的刷新可能重叠，后发的
// 请求才是想要的答案。会话代次挡不住这种逆序，资源代次可以。
const deviceRequests = new Sequence();

const deviceCount = computed(() => devices.value.length);

function showToast(title: string, message = "", kind: "ok" | "err" = "ok") {
  toast.value = { title, message, kind };
  if (toastTimer !== undefined) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.value = null;
  }, kind === "err" ? 6000 : 3200);
}

function dismissToast() {
  toast.value = null;
  if (toastTimer !== undefined) window.clearTimeout(toastTimer);
}

/**
 * 会话失效的唯一出口：清凭证、回登录页、停轮询、丢界面缓存。
 * 只有当前会话的 401 或用户主动退出能到这里：自己的请求先按代次判定，
 * 子组件的 401 只会来自当前挂载的面板（换会话时面板整体卸载，旧实例的
 * 事件不再送达），因此都不会误清新会话的凭证。
 */
function endSession(): void {
  session.next();
  api.logout();
  stopPolling();
  showNew.value = false;
  groups.value = [];
  releases.value = null;
  devices.value = [];
  authed.value = false;
}

function isUnauthorized(err: unknown): boolean {
  return err instanceof ApiError && err.status === 401;
}

/**
 * 读取请求失败的统一判定：当前会话的 401 走 endSession，旧代次的响应直接丢弃，
 * 其余错误返回 false，由调用方决定怎么提示。
 */
function handleReadError(err: unknown, gen: number): boolean {
  if (session.stale(gen)) return true;
  if (!isUnauthorized(err)) return false;
  endSession();
  return true;
}

function startPolling(gen: number): void {
  stopPolling();
  pollTimer = window.setInterval(() => {
    void loadDevices(gen).catch((err) => {
      // 轮询失败保持上一屏数据，下一轮再试。
      handleReadError(err, gen);
    });
  }, POLL_MS);
}

function stopPolling(): void {
  if (pollTimer !== undefined) {
    window.clearInterval(pollTimer);
    pollTimer = undefined;
  }
}

/**
 * 取设备与分组。失败原样抛出，由调用方决定结束会话还是提示。
 * 两张列表是同一个资源的两个视图，一起领号一起落地：会话换了、或这次之后又发了
 * 一次列表请求，这份结果都丢弃，免得旧响应把新设备盖掉。
 */
async function loadDevices(gen: number): Promise<void> {
  const request = deviceRequests.next();
  const [nextDevices, nextGroups] = await Promise.all([api.listDevices(), api.listGroups()]);
  if (session.stale(gen) || deviceRequests.stale(request)) return;
  devices.value = nextDevices;
  groups.value = nextGroups;
}

async function loadReleases(gen: number): Promise<void> {
  try {
    const next = await api.getReleases();
    if (!session.stale(gen)) releases.value = next;
  } catch (err) {
    handleReadError(err, gen);
  }
}

/** 重取发布状态：进入设置页与更新页的「重试」都走这里，失败仍按既有规则处理。 */
function refreshReleases(): void {
  void loadReleases(session.current());
}

/** 登录成功的唯一路径：设备列表真的取到了才算进来，之后才开轮询。 */
async function enterConsole(gen: number): Promise<void> {
  await loadDevices(gen);
  if (session.stale(gen)) return;
  authed.value = true;
  startPolling(gen);
  void loadReleases(gen);
}

async function login(token: string): Promise<void> {
  // 新会话从提交登录开始算：此前在途的请求（含首屏初始化）都属旧代次。
  const gen = session.next();
  loginError.value = "";
  loginBusy.value = true;
  try {
    await api.auth(token);
  } catch (err) {
    loginError.value = isUnauthorized(err) ? "访问令牌错误" : loginFailureText(err);
    loginBusy.value = false;
    return;
  }
  try {
    await enterConsole(gen);
  } catch (err) {
    // 初始化没成功就不算登录：清掉刚换来的凭证，留在登录页。
    endSession();
    loginError.value = loginFailureText(err);
  }
  loginBusy.value = false;
}

function loginFailureText(err: unknown): string {
  return err instanceof Error ? err.message : "登录失败";
}

/** 切页的唯一入口：窄屏下顺手把抽屉收起来；设置页有未保存草稿时先确认。 */
function go(next: Page): void {
  navOpen.value = false;
  if (next !== "config" && page.value === "config" && (settingsView.value?.hasDraft() ?? false)) {
    pendingPage.value = next;
    return;
  }
  void router.push({ name: next });
}

function confirmLeaveSettings(): void {
  const next = pendingPage.value;
  pendingPage.value = null;
  if (next) void router.push({ name: next });
}

function cancelLeaveSettings(): void {
  pendingPage.value = null;
}

function closeNav(): void {
  navOpen.value = false;
}

/** 侧栏抽屉只在窄屏成立：窗口变宽时收回，不留一个看不见的展开态。 */
function onResize(): void {
  if (window.innerWidth > 760) navOpen.value = false;
}

async function refreshDevices(): Promise<void> {
  const gen = session.current();
  try {
    await loadDevices(gen);
  } catch (err) {
    if (handleReadError(err, gen)) return;
    showToast("刷新失败", err instanceof Error ? err.message : "", "err");
  }
}

function onCreated(): void {
  const gen = session.current();
  void loadDevices(gen).catch((err) => {
    // 新建设备已经成功，列表下一轮轮询也会刷新；这里只保证 401 能结束会话。
    handleReadError(err, gen);
  });
}

function onSaved(next: ReleasesPayload) {
  releases.value = next;
}

// 设备详情的内联展开由 DevicesView 自己关；这里只剩新建设备的对话框。
function closeOverlays() {
  if (showNew.value) showNew.value = false;
}

function onEscape(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  if (navOpen.value) {
    closeNav();
    return;
  }
  closeOverlays();
}

onMounted(async () => {
  window.addEventListener("keydown", onEscape);
  window.addEventListener("resize", onResize);
  const gen = session.current();
  try {
    await enterConsole(gen);
  } catch (err) {
    // 初始化没成功就不进控制台：401 结束会话，其余错误停在登录页。
    handleReadError(err, gen);
  }
});

// 发布状态只在登录后取一次，那一次失败后没有别的取数入口：进入设置页时再取一次，
// 失败后不刷新整页也能靠更新页的「重试」恢复。
watch(page, (next) => {
  if (next === "config") refreshReleases();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onEscape);
  window.removeEventListener("resize", onResize);
  stopPolling();
  if (toastTimer !== undefined) window.clearTimeout(toastTimer);
});
</script>

<template>
  <LoginView v-if="!authed" :error="loginError" :busy="loginBusy" @submit="login" />

  <template v-else>
    <div class="frame">
      <header class="app-header">
      <button
        class="nav-toggle"
        type="button"
        aria-label="打开导航"
        :aria-expanded="navOpen ? 'true' : 'false'"
        @click="navOpen = !navOpen"
      >
        <svg viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true">
          <path d="M3 4.9h12M3 9h12M3 13.1h12" />
        </svg>
      </button>
      <div class="brand">
        <BrandMark :size="24" />
        Mesh <small>控制平台</small>
      </div>
      <nav class="segmented app-tabs" aria-label="主导航">
        <button
          type="button"
          :class="{ on: page === 'device' }"
          :aria-current="page === 'device' ? 'page' : undefined"
          @click="go('device')"
        >
          设备<span class="n">{{ deviceCount || "" }}</span>
        </button>
        <button
          type="button"
          :class="{ on: page === 'log' }"
          :aria-current="page === 'log' ? 'page' : undefined"
          @click="go('log')"
        >
          日志
        </button>
        <button
          type="button"
          :class="{ on: page === 'config' }"
          :aria-current="page === 'config' ? 'page' : undefined"
          @click="go('config')"
        >
          设置
        </button>
      </nav>
      <div class="spacer" />
      <span class="who">admin</span>
      <button type="button" @click="endSession">退出</button>
      </header>

      <div v-if="navOpen" class="nav-backdrop" @click="closeNav" />
      <nav v-if="navOpen" class="nav-menu" aria-label="主导航">
        <div class="nav-tray">
          <button
            class="nav"
            :class="{ on: page === 'device' }"
            :aria-current="page === 'device' ? 'page' : undefined"
            type="button"
            @click="go('device')"
          >
            设备
            <span class="count">{{ deviceCount || "" }}</span>
          </button>
          <button
            class="nav"
            :class="{ on: page === 'log' }"
            :aria-current="page === 'log' ? 'page' : undefined"
            type="button"
            @click="go('log')"
          >
            日志
          </button>
          <button
            class="nav"
            :class="{ on: page === 'config' }"
            :aria-current="page === 'config' ? 'page' : undefined"
            type="button"
            @click="go('config')"
          >
            设置
          </button>
        </div>
      </nav>

      <main class="content" :class="{ flush: page === 'log' }">
        <DevicesView
          v-if="page === 'device'"
          :devices="devices"
          :groups="groups"
          @create="showNew = true"
          @refresh="refreshDevices"
          @toast="showToast"
          @unauthorized="endSession"
        />
        <SettingsView
          v-else-if="page === 'config'"
          ref="settingsView"
          :panel="settingsPanel"
          :releases="releases"
          @select="settingsPanel = $event"
          @saved="onSaved"
          @refresh="refreshReleases"
          @toast="showToast"
          @unauthorized="endSession"
        />
        <LogsView v-else @toast="showToast" @unauthorized="endSession" />
      </main>
    </div>

    <NewDeviceDialog
      v-if="showNew"
      :devices="devices"
      @close="showNew = false"
      @created="onCreated"
      @toast="showToast"
      @unauthorized="endSession"
    />

    <ConfirmDialog
      v-if="pendingPage"
      title="离开设置页？"
      confirm-label="放弃改动并离开"
      danger
      @cancel="cancelLeaveSettings"
      @confirm="confirmLeaveSettings"
    >
      模板或服务定义还有未保存的改动，离开设置页后这些改动会丢失。
    </ConfirmDialog>
  </template>

  <ToastHost :toast="toast" @close="dismissToast" />
</template>
