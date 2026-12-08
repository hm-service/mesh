<script setup lang="ts">
// 品牌标记：与安装包图标、控制台 favicon 同一张图的 24px 内联版。
// 几何与 client/frontend/src/icons.ts 的 MARK_* 一致，两端页头因此是同一枚标。
withDefaults(defineProps<{ size?: number }>(), { size: 24 });

const PLATE = "#131C2E";
const SPARK = "#38BDF8";
const RECT = { x: 1, y: 1, width: 22, height: 22, rx: 5.2 };
const LINK = "M12 6.6 6.2 16.2h11.6z";
const NODES = [
  { cx: 12, cy: 6.6 },
  { cx: 6.2, cy: 16.2 },
  { cx: 17.8, cy: 16.2 },
];
</script>

<template>
  <svg :width="size" :height="size" viewBox="0 0 24 24" aria-hidden="true" class="mark">
    <rect
      :x="RECT.x"
      :y="RECT.y"
      :width="RECT.width"
      :height="RECT.height"
      :rx="RECT.rx"
      :fill="PLATE"
    />
    <path :d="LINK" fill="none" :stroke="SPARK" stroke-width="1.55" stroke-linejoin="round" />
    <circle v-for="node in NODES" :key="node.cx" :cx="node.cx" :cy="node.cy" r="1.95" fill="#fff" />
  </svg>
</template>

<style scoped>
.mark {
  display: block;
  flex: none;
}
</style>
