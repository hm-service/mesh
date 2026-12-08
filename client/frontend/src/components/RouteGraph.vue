<script setup lang="ts">
import { computed } from "vue";
import { latencyText, pathText } from "../format";
import type { NodeRow } from "../api/types";

// 行内展开的链路图：只画「本机 → …中间跳… → 该节点」这一条路径。
// 与拓扑页那张全景图不同：这里没有布局算法，跳数固定是数据里的一串，
// 横向排开即可，宽度按跳数算、最多撑满一行。
const props = defineProps<{ node: NodeRow; localName: string; localIp: string }>();

interface Stop {
  key: string;
  name: string;
  ip: string;
  kind: "self" | "hop" | "relay" | "direct";
}

const stops = computed<Stop[]>(() => {
  const out: Stop[] = [
    { key: "self", name: props.localName || "本机", ip: props.localIp || "—", kind: "self" },
  ];
  for (const hop of props.node.path ?? []) {
    out.push({ key: hop.ip, name: hop.hostname || hop.ip, ip: hop.ip, kind: "hop" });
  }
  out.push({
    key: props.node.ip,
    name: props.node.hostname || props.node.ip,
    ip: props.node.ip,
    kind: props.node.pathKind === "relay" ? "relay" : "direct",
  });
  return out;
});

const hops = computed(() => (props.node.path ?? []).length);
const relayed = computed(() => props.node.pathKind === "relay" || hops.value > 0);

// 中继节点却没有中间跳：路径没取到（core 查询失败或路由表缺项）。这时不能把它画成
// 直连——图上一根线会让人以为真的直连，所以单独标出来。
const missingPath = computed(() => props.node.pathKind === "relay" && hops.value === 0);
</script>

<template>
  <div class="route">
    <ol class="chain">
      <li v-for="(stop, index) in stops" :key="stop.key" class="stop" :class="stop.kind">
        <i v-if="index > 0" class="link" :class="{ relay: relayed }" aria-hidden="true" />
        <span class="box">
          <span class="n1">{{ stop.name }}</span>
          <span class="n2">{{ stop.ip }}</span>
        </span>
      </li>
    </ol>
    <dl class="facts">
      <div>
        <dt>路径</dt>
        <dd>{{ pathText(node.pathKind) }}</dd>
      </div>
      <div>
        <dt>跳数</dt>
        <dd>{{ node.hops }}</dd>
      </div>
      <div>
        <dt>协议</dt>
        <dd>{{ (node.tunnels ?? []).join(", ") || "—" }}</dd>
      </div>
      <div>
        <dt>延迟</dt>
        <dd>{{ latencyText(node.latencyMs) }}</dd>
      </div>
      <div v-if="node.pathIncomplete">
        <dt>备注</dt>
        <dd class="warn">路径只走到这一跳，后面推不出来</dd>
      </div>
      <div v-else-if="missingPath">
        <dt>备注</dt>
        <dd class="warn">经中继但没取到中间节点，这里只画到本机</dd>
      </div>
    </dl>
  </div>
</template>

<style scoped>
.route {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--s3) var(--s5);
  padding: var(--s3) var(--s3) var(--s3) calc(12px + 7px + 10px);
}

/* 链路横排；节点多时整条链换行，不横向滚动。 */
.chain {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0;
  margin: 0;
  padding: 0;
  list-style: none;
  min-width: 0;
}
.stop {
  display: flex;
  align-items: center;
  min-width: 0;
}

/* 连线：一段横线，中继时用虚线。用 --faint 而不是 --line：在 wash 底上那条线几乎看不见。 */
.link {
  display: block;
  width: 34px;
  height: 0;
  flex: none;
  border-top: 1.5px solid var(--faint);
  margin: 0 2px;
}
.link.relay {
  border-top-style: dashed;
  border-top-color: var(--lamp-half);
}

.box {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  padding: 6px 10px;
  border: 1px solid var(--line);
  border-radius: var(--r2);
  background: var(--card);
}
.stop.self .box {
  background: var(--accent-weak);
  border-color: var(--accent);
}
.stop.hop .box {
  background: var(--wash);
  border-style: dashed;
  border-color: var(--faint);
}
.stop.relay .box {
  border-color: var(--lamp-half);
}
.n1 {
  font-size: var(--fs-sm);
  font-weight: 500;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 150px;
}
.n2 {
  font-size: var(--fs-xs);
  color: var(--faint);
  font-variant-numeric: tabular-nums;
}

.facts {
  display: flex;
  flex-wrap: wrap;
  gap: 2px var(--s4);
  margin: 0;
}
.facts > div {
  display: flex;
  align-items: baseline;
  gap: 6px;
}
.facts dt {
  font-size: var(--fs-xs);
  color: var(--faint);
}
.facts dd {
  margin: 0;
  font-size: var(--fs-xs);
  color: var(--ink-2);
  font-variant-numeric: tabular-nums;
}
.facts dd.warn {
  color: var(--warn);
}
</style>
