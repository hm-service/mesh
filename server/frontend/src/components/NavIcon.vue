<script setup lang="ts">
// 导航图标：24 的框、1.7 描边，与客户端面板同一套画法。
// 图标只是形状，语义由旁边的文字承担。
defineProps<{ id: "device" | "log" | "config" }>();
</script>

<template>
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <template v-if="id === 'device'">
      <circle cx="12" cy="5.2" r="2.3" />
      <circle cx="5.2" cy="18.6" r="2.3" />
      <circle cx="18.8" cy="18.6" r="2.3" />
      <path d="M12 7.5v4.2M10.4 13.6l-3.2 3.1M13.6 13.6l3.2 3.1" />
    </template>
    <template v-else-if="id === 'log'">
      <path d="M4 5.8h16M4 12h16M4 18.2h9.5" />
    </template>
    <template v-else>
      <path d="M4 8h16M4 16h16" />
      <circle class="dot" cx="9" cy="8" r="2.1" />
      <circle class="dot" cx="15" cy="16" r="2.1" />
    </template>
  </svg>
</template>

<style scoped>
svg {
  flex: none;
  width: 16px;
  height: 16px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.7;
  stroke-linecap: round;
  stroke-linejoin: round;
}
/* 滑块的两个实心点盖在横线上：用当前色填充，跟着选中态变蓝。 */
.dot {
  fill: currentColor;
  stroke: none;
}
</style>
