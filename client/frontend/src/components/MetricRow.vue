<script setup lang="ts">
import type { VNode } from "vue";

// 指标行：四格一行，格内三行（名称 / 数值 / 说明）。数值允许是节点数组，
// 以便在一个数后面挂单位。
export interface Metric {
  key: string;
  label: string;
  value: string | VNode[];
  note?: string;
  warn?: boolean;
}

defineProps<{ cells: Metric[] }>();
</script>

<template>
  <div class="metrics">
    <div v-for="cell in cells" :key="cell.key">
      <span class="metric-k">{{ cell.label }}</span>
      <span class="metric-v" :class="{ warn: cell.warn }">{{ cell.value }}</span>
      <span class="metric-n">{{ cell.note || "\u00a0" }}</span>
    </div>
  </div>
</template>
