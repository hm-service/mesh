<script setup lang="ts">
import { computed } from "vue";
import { faultText, overallText, type FaultState, type OverallState } from "../format";

// 全局状态位：一个胶囊、一盏灯、一句话。整块界面上只有这一处给「整体怎么样」下结论，
// 页面里那些更细的状态（每个平面、每个节点）都只是它的分解。
//
// fault 只在两个平面都不通时出现：那时「离线」说不清是没配置还是本机出错，
// 引擎的 status 能补上这一层。
const props = defineProps<{ state: OverallState; fault?: FaultState }>();

const text = computed(() => (props.fault ? faultText(props.fault) : overallText(props.state)));
const lamp = computed(() => {
  if (props.fault) return "none";
  if (props.state === "full") return "full";
  if (props.state === "control" || props.state === "vpn") return "half";
  if (props.state === "pending") return "pending";
  return "none";
});
const tone = computed(() => {
  if (props.fault) return "none";
  if (props.state === "full" || props.state === "pending") return "";
  if (props.state === "none") return "none";
  return "half";
});
</script>

<template>
  <span class="pill" :class="tone" role="status">
    <i class="lamp" :class="lamp" />
    <span>{{ text }}</span>
  </span>
</template>