<script setup lang="ts">
import { computed, onMounted, onUnmounted } from "vue";
import { RouterLink, RouterView } from "vue-router";
import AppBar from "./components/AppBar.vue";
import StatusPill from "./components/StatusPill.vue";
import { refresh, useClient } from "./client";
import { faultOf, overallState } from "./format";
import { TABS } from "./router";

const { snapshot, banner } = useClient();

// 整机状态收一处：主控面与数据面的组合决定灯与文案，页内不再各自判断一遍。
const overall = computed(() => overallState(snapshot.value?.controlConnected, snapshot.value?.reachable));
const fault = computed(() => faultOf(snapshot.value?.status, snapshot.value?.controlConnected, snapshot.value?.reachable));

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
    <AppBar>
      <template #tabs>
        <RouterLink
          v-for="tab in TABS"
          :key="tab.id"
          :to="{ name: tab.id }"
        >
          {{ tab.label }}
        </RouterLink>
      </template>
      <template #end>
        <StatusPill :state="overall" :fault="fault" />
      </template>
    </AppBar>

    <div v-if="banner" class="notice error banner">{{ banner }}</div>

    <main class="body">
      <RouterView />
    </main>
  </div>
</template>

<style scoped>
.shell{display:flex;flex-direction:column;height:100%;overflow:hidden}
.banner{border-radius:0;border-left:0;border-right:0;border-top:0}
.body{flex:1 1 auto;min-height:0;display:flex;flex-direction:column;overflow:hidden;background:var(--bg)}
</style>
