<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useClient } from "../client";
import {
  joinOrDash,
  latencyText,
  pathText,
  routeText,
  TOPOLOGY_UNKNOWN_HINT,
  TOPOLOGY_UNKNOWN_TEXT,
} from "../format";
import { BOX_H, BOX_W, buildTopology, CX, CY, H, W, type GNode } from "../topology";

const { nodes, snapshot } = useClient();

// 勾选集合默认全选：五六个节点时一眼看全，多了再取消。
const picked = ref(new Set<string>());
const focused = ref("");
let seeded = false;

// 节点表为 null 表示拓扑未知（core 在跑但查询失败）：它与「core 未运行、
// 一台节点都没有」是两件事，界面要出提示而不是空图。
const known = computed(() => nodes.value !== null);

// 本机由中间的固定框表示，不参与勾选与环形排布。
const candidates = computed(() => (nodes.value ?? []).filter((node) => node.pathKind !== "me"));

const pickedList = computed(() => candidates.value.filter((node) => picked.value.has(node.ip)));

// 头一两帧数据还是空的，等真拿到节点再落默认全选，否则会被空列表清掉。
watch(
  candidates,
  (list) => {
    if (seeded || !list.length) return;
    seeded = true;
    picked.value = new Set(list.map((node) => node.ip));
  },
  { immediate: true },
);

function isPicked(ip: string): boolean {
  return picked.value.has(ip);
}

function toggle(ip: string): void {
  const next = new Set(picked.value);
  if (next.has(ip)) next.delete(ip);
  else next.add(ip);
  picked.value = next;
}

// 点一个节点 = 看它到本机的那条链，再点一次收起；图上与左侧列表共用这一个状态。
function toggleFocus(ip: string): void {
  focused.value = focused.value === ip ? "" : ip;
}

// 取消勾选后这个节点就不在图上，高亮与详情一起收起来。
watch(pickedList, (list) => {
  if (focused.value && !list.some((node) => node.ip === focused.value)) focused.value = "";
});

const allPicked = computed(
  () => candidates.value.length > 0 && pickedList.value.length === candidates.value.length,
);

function toggleAll(): void {
  picked.value = allPicked.value ? new Set() : new Set(candidates.value.map((node) => node.ip));
}

interface Edge {
  key: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  relay: boolean;
  /** 路径只画到已知的那一段：这段之后链就断了，不能当成整条。 */
  broken: boolean;
  label: string;
  lx: number;
  ly: number;
}

function edge(
  key: string,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  relay: boolean,
  broken: boolean,
  label: string,
): Edge {
  return { key, x1, y1, x2, y2, relay, broken, label, lx: (x1 + x2) / 2, ly: (y1 + y2) / 2 };
}

// 位置由路径决定：直接可达的节点在内环，经 k 跳的落在第 k+1 层，
// 角度取父节点扇区的中心，所以连线永远是短的、向外的。
// 路径上的中间节点即使没被勾选也会补进来——中继必须画出来，否则一条虚线
// 标着「经 ali-seed」却说不出它到底接在哪。
// 纯计算在 topology.ts，由单测覆盖。
const tree = computed(() => buildTopology(pickedList.value));

// 中继除了"经过谁"还要看行本身：路径只走到半路时 path 可能一段都没有，
// 这一行仍然是 relay。
function isRelay(node: GNode): boolean {
  return node.hop || node.row?.pathKind === "relay" || (node.row?.path?.length ?? 0) > 0;
}

// 每条边只画一次：从父节点到子节点。父节点不在图里时退回本机直连。
//
// 路径只走到半路（pathIncomplete）时，已经走到的那一段是真的，照常画出来；但
// 通向目标的那一小段画成虚线并标注，说明链到此为止——否则图上会把半截链当成
// 整条路径。中间跳是为画链路补出来的占位节点，不看它们的 pathIncomplete。
const edges = computed<Edge[]>(() => {
  const { placed, parent } = tree.value;
  const pos = new Map(placed.map((item) => [item.node.ip, item]));
  const out: Edge[] = [];
  for (const item of placed) {
    const ownerIp = parent.get(item.node.ip) ?? "";
    const owner = ownerIp ? pos.get(ownerIp) : undefined;
    const relay = isRelay(item.node);
    const broken = item.node.row?.pathIncomplete === true;
    if (owner) {
      out.push(
        edge(
          item.node.ip,
          owner.x,
          owner.y,
          item.x,
          item.y,
          relay,
          broken,
          broken ? "路径不完整" : "",
        ),
      );
      continue;
    }
    // 中间跳一定会被补进图里，只有数据自相矛盾时才会退回这条带标签的直连。
    const hop = item.node.row?.path?.at(-1) ?? null;
    out.push(
      edge(
        "root-" + item.node.ip,
        CX,
        CY,
        item.x,
        item.y,
        relay,
        broken,
        broken ? "路径不完整" : hop ? "经 " + (hop.hostname || hop.ip) : "",
      ),
    );
  }
  return out;
});

// 层数多了就整体缩小，而不是把外环裁掉。
const canvas = computed(() => {
  const items = tree.value.placed;
  if (!items.length) return { x: 0, y: 0, w: W, h: H };
  let minX = CX - BOX_W / 2;
  let maxX = CX + BOX_W / 2;
  let minY = CY - BOX_H / 2;
  let maxY = CY + BOX_H / 2;
  for (const item of items) {
    minX = Math.min(minX, item.x - BOX_W / 2);
    maxX = Math.max(maxX, item.x + BOX_W / 2);
    minY = Math.min(minY, item.y - BOX_H / 2);
    maxY = Math.max(maxY, item.y + BOX_H / 2);
  }
  const w = Math.max(W, maxX - minX + 72);
  const h = Math.max(H, maxY - minY + 72);
  return { x: (minX + maxX - w) / 2, y: (minY + maxY - h) / 2, w, h };
});

const focusedNode = computed(
  () => (nodes.value ?? []).find((node) => node.ip === focused.value) ?? null,
);

const focusedRoute = computed(() => (focusedNode.value ? routeText(focusedNode.value) : "—"));

const directCount = computed(
  () => pickedList.value.filter((node) => node.pathKind === "direct").length,
);
const relayCount = computed(
  () => pickedList.value.filter((node) => node.pathKind === "relay").length,
);

// 高亮从聚焦节点到本机的整条链：顺着 parent 往上走，边键与 edges 里的生成方式一致
// （有父节点时用子节点 IP，直接挂在本机下的用 "root-" + IP）。
const trace = computed(() => {
  const edges = new Set<string>();
  const nodes = new Set<string>();
  const parent = tree.value.parent;
  let ip = focused.value;
  // 数据成环时 parent 会一直指下去：走有限步就停。
  for (let step = 0; ip && step < 32; step += 1) {
    nodes.add(ip);
    if (!parent.has(ip)) break;
    const owner = parent.get(ip) ?? "";
    edges.add(owner ? ip : "root-" + ip);
    ip = owner;
  }
  return { edges, nodes };
});

const tracing = computed(() => focused.value !== "");
</script>

<template>
  <div class="topo">
    <aside class="picker">
      <div class="picker-head">
        <span>节点 {{ known ? candidates.length : "—" }} 个</span>
        <button type="button" @click="toggleAll">{{ allPicked ? "全不选" : "全选" }}</button>
      </div>
      <div class="picker-list">
        <!-- 一行管两件事：勾选决定画不画，点行本身是把那条链高亮出来。
             所以行不是 label——否则点空白也会连带勾掉复选框。 -->
        <div
          v-for="node in candidates"
          :key="node.ip"
          class="item"
          :class="{ active: focused === node.ip }"
          role="button"
          tabindex="0"
          @click="toggleFocus(node.ip)"
          @keydown.enter="toggleFocus(node.ip)"
        >
          <input
            type="checkbox"
            :checked="isPicked(node.ip)"
            @click.stop
            @change="toggle(node.ip)"
          />
          <span class="body">
            <span class="line1">
              <span class="name">{{ node.hostname || node.ip }}</span>
              <span class="lat">{{ latencyText(node.latencyMs) }}</span>
            </span>
            <span class="line2">
              <span class="ip">{{ node.ip }}</span>
              <span class="tag" :class="node.pathKind">{{ pathText(node.pathKind) }}</span>
            </span>
          </span>
        </div>
        <div v-if="!candidates.length" class="picker-empty">
          {{ known ? "暂无节点数据。" : TOPOLOGY_UNKNOWN_TEXT }}
        </div>
      </div>
    </aside>

    <section class="canvas">
      <div v-if="!known" class="empty-state">
        <strong>{{ TOPOLOGY_UNKNOWN_TEXT }}</strong>
        <p>{{ TOPOLOGY_UNKNOWN_HINT }}</p>
      </div>

      <div v-else-if="!pickedList.length" class="empty-state">
        <strong>还没有选中节点</strong>
        <p>在左侧勾选节点，这里会画出它们到本机的路径。</p>
        <button v-if="candidates.length" type="button" @click="toggleAll">
          全选 {{ candidates.length }} 个节点
        </button>
      </div>

      <svg
        v-else
        :class="{ tracing }"
        :viewBox="`${canvas.x} ${canvas.y} ${canvas.w} ${canvas.h}`"
        preserveAspectRatio="xMidYMid meet"
        role="img"
        aria-label="节点拓扑"
      >
        <line
          v-for="line in edges"
          :key="line.key"
          :x1="line.x1"
          :y1="line.y1"
          :x2="line.x2"
          :y2="line.y2"
          :class="{ relay: line.relay, broken: line.broken, lit: trace.edges.has(line.key) }"
          class="edge"
        />

        <g
          v-for="line in edges.filter((e) => e.label)"
          :key="line.key + '-label'"
          class="edge-label"
        >
          <rect :x="line.lx - 34" :y="line.ly - 9" width="68" height="18" rx="9" />
          <text :x="line.lx" :y="line.ly + 4" text-anchor="middle">{{ line.label }}</text>
        </g>

        <g class="self" @click="focused = ''">
          <rect :x="CX - BOX_W / 2" :y="CY - BOX_H / 2" :width="BOX_W" :height="BOX_H" rx="8" />
          <text class="n1" :x="CX - BOX_W / 2 + 12" :y="CY + 1">
            {{ snapshot?.hostname || "本机" }}
          </text>
          <text class="n2" :x="CX - BOX_W / 2 + 12" :y="CY + 18">
            {{ snapshot?.localIp || "—" }}
          </text>
          <text class="n3" :x="CX + BOX_W / 2 - 12" :y="CY + 18" text-anchor="end">本机</text>
        </g>

        <g
          v-for="item in tree.placed"
          :key="item.node.ip"
          class="node"
          :class="[
            item.node.hop ? 'hop' : item.node.row?.pathKind,
            { focused: focused === item.node.ip, lit: trace.nodes.has(item.node.ip) },
          ]"
          :transform="`translate(${item.x - BOX_W / 2}, ${item.y - BOX_H / 2})`"
          @click="item.node.hop ? null : toggleFocus(item.node.ip)"
        >
          <rect :width="BOX_W" :height="BOX_H" rx="8" />
          <text class="n1" x="12" y="22">{{ item.node.hostname || item.node.ip }}</text>
          <text class="n2" x="12" y="40">{{ item.node.ip }}</text>
          <text class="n3" :x="BOX_W - 12" y="40" text-anchor="end">
            {{ item.node.hop ? "中继" : latencyText(item.node.row?.latencyMs) }}
          </text>
        </g>
      </svg>

      <!-- 选中节点的详情是一行状态栏：浮在图上会盖住正要高亮的那条链（窄窗口尤其明显），
           挪到图例上方，图例固定在卡片底边、不跟着跳。 -->
      <div v-if="focusedNode" class="selection">
        <strong>{{ focusedNode.hostname || focusedNode.ip }}</strong>
        <span class="mono">{{ focusedNode.ip || "—" }}</span>
        <span
          ><span class="label">路径</span
          ><span class="route" :title="focusedRoute">{{ focusedRoute }}</span></span
        >
        <span><span class="label">延迟</span>{{ latencyText(focusedNode.latencyMs) }}</span>
        <span><span class="label">协议</span>{{ joinOrDash(focusedNode.tunnels) }}</span>
        <span><span class="label">NAT</span>{{ focusedNode.natType || "—" }}</span>
        <span><span class="label">跳数</span>{{ focusedNode.hops || "—" }}</span>
        <button type="button" title="收起" @click="focused = ''">×</button>
      </div>

      <footer v-if="known" class="legend">
        <span class="key direct">直连</span>
        <span class="key relay">中继</span>
        <span class="key broken">路径不完整</span>
        <span class="sep">·</span>
        <span
          >已选 {{ pickedList.length }} / {{ candidates.length }} · 直连 {{ directCount }} · 中继
          {{ relayCount }}</span
        >
      </footer>
    </section>
  </div>
</template>

<style scoped>
.topo {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: 264px minmax(0, 1fr);
  overflow: hidden;
}

.picker {
  display: flex;
  flex-direction: column;
  min-height: 0;
  border-right: 1px solid var(--line);
  background: var(--wash);
}
.picker-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 11px 14px;
  border-bottom: 1px solid var(--line);
  font-size: var(--fs-sm);
  color: var(--muted);
}
.picker-head button {
  padding: 3px 10px;
  font-size: var(--fs-xs);
}
.picker-list {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: 6px;
  scrollbar-gutter: stable;
}

.item {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 8px 8px;
  border-radius: 7px;
  cursor: pointer;
}
.item:hover {
  background: var(--disc);
}
.item:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
}
.item.active {
  background: var(--accent-wash);
  box-shadow: inset 0 0 0 1px var(--accent-edge);
}
.item input {
  margin: 3px 0 0;
  accent-color: var(--accent);
  flex: 0 0 auto;
}
.body {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1 1 auto;
}
.line1,
.line2 {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.name {
  font-size: var(--fs-sm);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.lat {
  margin-left: auto;
  font-size: var(--fs-xs);
  color: var(--muted);
  flex: 0 0 auto;
}
.ip {
  font-size: var(--fs-xs);
  color: var(--muted);
}
/* 形状（高度、内边距、圆角、字号）取 base.css 的 .tag，这里只加本页的宽度限制与颜色。 */
.tag {
  margin-left: auto;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 120px;
}
.tag.direct {
  color: var(--ok);
  background: var(--ok-weak);
}
.tag.relay {
  color: var(--warn);
  background: var(--warn-weak);
}
.picker-empty {
  padding: 13px 8px;
  font-size: var(--fs-sm);
  color: var(--muted);
}

.canvas {
  position: relative;
  min-width: 0;
  display: flex;
  flex-direction: column;
  background: var(--card);
}
svg {
  flex: 1 1 0;
  min-height: 0;
  width: 100%;
  display: block;
  padding: 8px 12px 0;
}

.edge {
  stroke: var(--line);
  stroke-width: 1.4;
  transition:
    opacity var(--t),
    stroke var(--t);
}
.edge.relay {
  stroke: var(--lamp-half);
  stroke-dasharray: 5 4;
  opacity: 0.9;
}
/* 链只走到这里：点线比中继的虚线更"断"，并配一条「路径不完整」的边标签。 */
.edge.broken {
  stroke: var(--lamp-none);
  stroke-dasharray: 2 3;
  opacity: 0.9;
}

/* 高亮一条链：其余边压暗，链上的边染成主色并加粗（中继仍保留虚线，只是换个颜色）。 */
svg.tracing .edge {
  opacity: 0.28;
}
svg.tracing .edge.lit {
  opacity: 1;
  stroke: var(--accent);
  stroke-width: 2.2;
}
svg.tracing .edge-label {
  opacity: 0.35;
}

.edge-label rect {
  fill: var(--card);
  stroke: var(--line);
}
.edge-label text {
  font-size: var(--fs-xs);
  fill: var(--muted);
}

.self {
  cursor: pointer;
}
/* 本机节点要挡住底下的连线：这里用主色的不透明版，不是 8% 的 accent-weak。 */
.self rect {
  fill: var(--accent-wash);
  stroke: var(--accent);
  stroke-width: 1.4;
}
.node {
  cursor: pointer;
}
.node rect {
  fill: var(--card);
  stroke: var(--line);
  stroke-width: 1.2;
}
.node:hover rect {
  stroke: var(--accent);
  stroke-opacity: 0.6;
}
.node.relay rect {
  stroke: var(--lamp-half);
}
/* 中间跳是为画链路补出来的占位节点：虚线框、不可点，和真正的节点区分开。 */
.node.hop {
  cursor: default;
}
.node.hop rect {
  fill: var(--wash);
  stroke: var(--faint);
  stroke-dasharray: 3 3;
}
.node.hop .n1 {
  fill: var(--muted);
  font-weight: 400;
}
.node.hop .n3 {
  fill: var(--warn);
}
/* 链上的节点跟着边一起染主色；中继占位节点保留虚线框，只换颜色。 */
.node.lit rect {
  stroke: var(--accent);
  stroke-width: 1.6;
}
.node.focused rect {
  stroke: var(--accent);
  stroke-width: 2;
}

.self .n1,
.node .n1 {
  font-size: var(--fs-sm);
  fill: var(--ink);
  font-weight: 500;
}
.self .n2,
.node .n2 {
  font-size: var(--fs-xs);
  fill: var(--faint);
}
.self .n2 {
  fill: var(--muted);
}
.self .n3,
.node .n3 {
  font-size: var(--fs-xs);
  fill: var(--muted);
}

/* 一个都没勾选时给一块正经的空状态，而不是把本机摆在空画布正中。 */
.empty-state {
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 24px;
  text-align: center;
}
.empty-state strong {
  font-size: var(--fs);
  font-weight: 500;
  color: var(--ink);
}
.empty-state p {
  margin: 0;
  font-size: var(--fs-sm);
  color: var(--muted);
}
.empty-state button {
  margin-top: 10px;
  padding: 4px 12px;
  border: 1px solid var(--line);
  border-radius: 6px;
  background: var(--card);
  color: var(--ink);
  font: inherit;
  font-size: var(--fs-sm);
  cursor: pointer;
}
.empty-state button:hover {
  background: var(--wash);
}

.legend {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 7px 18px 11px;
  font-size: var(--fs-xs);
  color: var(--muted);
}
.legend .key {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.legend .key::before {
  content: "";
  width: 18px;
  height: 0;
  border-top-width: 2px;
  border-top-style: solid;
}
.legend .key.direct::before {
  border-top-color: var(--faint);
}
.legend .key.relay::before {
  border-top-color: var(--lamp-half);
  border-top-style: dashed;
}
.legend .key.broken::before {
  border-top-color: var(--faint);
  border-top-style: dotted;
}
.legend .sep {
  opacity: 0.5;
}

/* 选中节点的一行详情：与图例同处卡片底部，窄了自动换行。 */
.selection {
  flex: 0 0 auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 2px var(--s3);
  padding: 7px 18px 2px;
  border-top: 1px solid var(--hair);
  font-size: var(--fs-xs);
  color: var(--ink-2);
}
.selection strong {
  font-size: var(--fs-sm);
  font-weight: 600;
  color: var(--ink);
}
.selection .mono {
  font-family: var(--mono);
  color: var(--muted);
}
.selection .label {
  margin-right: 5px;
  color: var(--faint);
}
.selection .route {
  display: inline-block;
  max-width: 34ch;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  vertical-align: bottom;
}
.selection button {
  margin-left: auto;
  padding: 0 4px;
  border: 0;
  background: none;
  color: var(--muted);
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}
.selection button:hover {
  color: var(--ink);
}

button {
  border: 1px solid var(--line);
  background: var(--card);
  color: var(--ink);
  border-radius: 6px;
  font: inherit;
  cursor: pointer;
}
button:hover {
  filter: brightness(0.97);
}

@media (max-width: 820px) {
  .topo {
    grid-template-columns: 1fr;
    grid-template-rows: minmax(0, 200px) minmax(0, 1fr);
  }
  .picker {
    border-right: 0;
    border-bottom: 1px solid var(--line);
  }
}
</style>
