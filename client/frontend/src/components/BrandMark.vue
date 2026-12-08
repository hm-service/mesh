<script setup lang="ts">
import { MARK_LINK, MARK_NODES, MARK_PLATE, MARK_RECT, MARK_SPARK } from "../icons";

// 品牌标记：与安装包图标、控制台 favicon 是同一张图的矢量版，只在这里出现一次。
// 尺寸由父级控制（默认 24），内联进页头时不带外框与内边距。
withDefaults(defineProps<{ size?: number }>(), { size: 24 });
</script>

<template>
  <svg :width="size" :height="size" viewBox="0 0 24 24" aria-hidden="true" class="mark">
    <rect
      :x="MARK_RECT.x"
      :y="MARK_RECT.y"
      :width="MARK_RECT.width"
      :height="MARK_RECT.height"
      :rx="MARK_RECT.rx"
      :fill="MARK_PLATE"
    />
    <path
      :d="MARK_LINK"
      fill="none"
      :stroke="MARK_SPARK"
      stroke-width="1.55"
      stroke-linejoin="round"
    />
    <circle
      v-for="node in MARK_NODES"
      :key="node.cx"
      :cx="node.cx"
      :cy="node.cy"
      :r="node.r"
      fill="#fff"
    />
  </svg>
</template>

<style scoped>
.mark {
  display: block;
  flex: none;
}
</style>
