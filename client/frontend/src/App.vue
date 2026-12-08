<script setup lang="ts">
import { onMounted, onUnmounted } from "vue";
import { RouterView } from "vue-router";
import NavRail from "./components/NavRail.vue";
import { refresh, useClient } from "./client";

// 骨架是「左侧栏 + 主区」：导航、身份与连接动作都在侧栏，主区只放当前板块。
// 状态轮询留在这里——它只属于全局快照，跟哪个板块在当前页无关。
const { banner } = useClient();

const POLL_MS = 1000;
let timer: number | undefined;

function stopPolling(): void {
  if (timer !== undefined) {
    window.clearInterval(timer);
    timer = undefined;
  }
}

function startPolling(): void {
  stopPolling();
  if (document.hidden) return;
  timer = window.setInterval(() => void refresh(), POLL_MS);
}

// 面板在浏览器里，标签页切到后台时停掉轮询，回到前台立刻刷新一次。
function onVisibilityChange(): void {
  if (document.hidden) {
    stopPolling();
    return;
  }
  void refresh();
  startPolling();
}

onMounted(() => {
  document.addEventListener("visibilitychange", onVisibilityChange);
  void refresh();
  startPolling();
});

onUnmounted(() => {
  document.removeEventListener("visibilitychange", onVisibilityChange);
  stopPolling();
});
</script>

<template>
  <div class="shell">
    <NavRail />
    <div class="main">
      <div v-if="banner" class="notice error banner">{{ banner }}</div>
      <RouterView />
    </div>
  </div>
</template>

<style scoped>
.shell {
  display: grid;
  grid-template-columns: var(--nav-desktop) minmax(0, 1fr);
  height: 100%;
  overflow: hidden;
}
.main {
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg);
}
.banner {
  border-radius: 0;
  border-left: 0;
  border-right: 0;
  border-top: 0;
}
@media (max-width: 1100px) {
  .shell {
    grid-template-columns: var(--nav-tight) minmax(0, 1fr);
  }
}
</style>
