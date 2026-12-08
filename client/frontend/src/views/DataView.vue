<script setup lang="ts">
import { computed, ref } from "vue";
import { applyUpdate, setActionError, useClient } from "../client";
import { useManualRefresh } from "../refresh";
import MetricRow from "../components/MetricRow.vue";
import PageHead from "../components/PageHead.vue";
import RouteGraph from "../components/RouteGraph.vue";
import {
  errorMessage,
  joinOrDash,
  latencyClass,
  latencyNumber,
  latencyRangeText,
  latencyText,
  linkText,
  pathText,
  releaseVersion,
  sortNodes,
  TOPOLOGY_UNKNOWN_HINT,
  TOPOLOGY_UNKNOWN_NOTE,
  TOPOLOGY_UNKNOWN_TEXT,
} from "../format";
import type { NodeRow } from "../api/types";
import type { NodeSortKey, SortDirection } from "../format";
import { ARROW_ICON, ICON_SORT_ASC, ICON_SORT_DESC } from "../icons";
import TopologyView from "./TopologyView.vue";

const { snapshot, nodes, restarting } = useClient();

// 节点区域的两种呈现：列表与拓扑图。二者用同一份 nodes 数据，只是画法不同。
const nodeTab = ref<"list" | "topology">("list");

// 节点表有三种事实：core 未运行（空数组）、查询失败（null，拓扑未知）、有行。
// 未知时表格与拓扑图都不渲染，指标也写「—」——不能把「查不出来」说成 0 台。
const known = computed(() => nodes.value !== null);
const nodeCount = computed(() => (nodes.value === null ? null : nodes.value.length));

// 本机在节点表里单独占一行，指标和列表只统计其余节点。
// 这两个派生值只在 known 为真时被渲染，未知时的空数组合并不进画面。
const remote = computed(() => (nodes.value ?? []).filter((node) => node.pathKind !== "me"));
const localRow = computed(() => (nodes.value ?? []).find((node) => node.pathKind === "me") ?? null);
const directCount = computed(
  () => remote.value.filter((node) => node.pathKind === "direct").length,
);
const relayCount = computed(() => remote.value.filter((node) => node.pathKind === "relay").length);

// 延迟以毫秒下发，未知是 null；统计只算有数的那些。
const latency = computed(() => {
  const values = remote.value
    .map((node) => node.latencyMs)
    .filter((value): value is number => typeof value === "number" && Number.isFinite(value));
  if (!values.length) return null;
  const sum = values.reduce((total, value) => total + value, 0);
  // 平均值不在这里取整：显示端的「一位小数」由 latencyNumber 统一负责，
  // 中间先取整会把 6.877 变成 7，区间和均值就对不上了。
  return {
    min: Math.min(...values),
    max: Math.max(...values),
    avg: sum / values.length,
  };
});

// 展开中的那一行：同一时刻只展开一个，再点同一个收起。
const expanded = ref("");

function toggleExpand(ip: string): void {
  expanded.value = expanded.value === ip ? "" : ip;
}

const copied = ref("");
let copyTimer = 0;

function markCopied(ip: string): void {
  copied.value = ip;
  window.clearTimeout(copyTimer);
  copyTimer = window.setTimeout(() => {
    copied.value = "";
  }, 1200);
}

async function copyIp(ip: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(ip);
    markCopied(ip);
  } catch {
    setActionError("复制失败：浏览器拒绝了剪贴板访问");
  }
}

// 排序拆成两个下拉：一个选按什么排，一个选升序还是降序。两件事互不干扰——
// 换字段时方向保留，不会因为换列就把降序悄悄改回升序。
// 本机行不在这里排：模板里单独占第一行，remote 已经把本机过滤掉了。
const sortKey = ref<NodeSortKey>("ip");
const sortDirection = ref<SortDirection>("asc");
const rows = computed(() => sortNodes(remote.value, sortKey.value, sortDirection.value));

function toggleDirection(): void {
  sortDirection.value = sortDirection.value === "asc" ? "desc" : "asc";
}

// 颜色类名加前缀：页面里已有一个 `.unknown`（拓扑未知整块），裸用 unknown 会
// 让延迟格子继承它的 padding 与字号，把轨道撑成 28px 高。
function latencyClassOf(node: NodeRow): string {
  return "latency-" + latencyClass(node.latencyMs);
}

// 手动刷新：refresh(true) 会排在在途请求后面再拉一次，不等下一个 tick。
const { busy: refreshing, run: onRefresh } = useManualRefresh();

async function onCopy(): Promise<void> {
  const ip = snapshot.value?.localIp;
  if (!ip) return;
  try {
    await navigator.clipboard.writeText(ip);
    // 与行内点地址共用同一个「已复制」标记：两处复制的是同一个值，反馈也该一致。
    markCopied(ip);
  } catch {
    setActionError("复制失败：浏览器拒绝了剪贴板访问");
  }
}

// 顶部更新提示条：state 为空表示没有可更新的版本。
const update = computed(() => {
  const current = snapshot.value;
  if (!current || !current.updateState) return null;
  const name = current.updateVersion ? " " + current.updateVersion : "";
  if (current.updateState === "downloading")
    return { kind: "busy" as const, text: "正在下载新版本" + name + "…" };
  if (current.updateState === "ready")
    return {
      kind: "ready" as const,
      text: "新版本" + name + " 已就绪，更新后客户端会重启（网络中断几秒）",
    };
  // 还会自己再试：传输失败没满一轮、内容失败没满上限。文案由后端带计数拼好，
  // 这里只负责不让它看起来像坏了——不给「重试」按钮，等下一拍心跳。
  if (current.updateState === "retrying")
    return { kind: "busy" as const, text: "新版本" + name + " " + current.updateError };
  // 停手态：内容失败用完上限或交接没被接收。不点重试、不换版本就一直这样。
  return { kind: "error" as const, text: "新版本" + name + " 更新失败：" + current.updateError };
});

async function onApplyUpdate(): Promise<void> {
  if (!window.confirm("安装新版本并重启客户端？网络会中断几秒。")) return;
  await runApplyUpdate();
}

// 失败态的“重试”不一定是“装一个已经下好的包”：包没下完时后端会重新下一份，
// 下完才重启。确认框的文案要同时覆盖这两种情况。
async function onRetryUpdate(): Promise<void> {
  if (!window.confirm("重试更新？下载完成后客户端会重启，网络会中断几秒。")) return;
  await runApplyUpdate();
}

async function runApplyUpdate(): Promise<void> {
  try {
    await applyUpdate();
  } catch (err) {
    setActionError("更新失败: " + errorMessage(err));
  }
}

// 两个平面各自的三态与灯。判据在引擎里（control_state / reachable），面板只负责把它
// 说成人话：主控面是与控制面通不通，数据面是 VPN 通不通。灯色与整体状态共用同一套 .lamp 类。
function lampOf(value: boolean | undefined): string {
  if (value === true) return "full";
  if (value === false) return "none";
  return "pending";
}

const meshLamp = computed(() => lampOf(snapshot.value?.controlConnected));
const vpnLamp = computed(() => lampOf(snapshot.value?.reachable));
const meshText = computed(() => linkText(snapshot.value?.controlConnected));
const vpnText = computed(() => linkText(snapshot.value?.reachable));

// 标题是页面名，副行只放这台机器是谁、在哪里——本机名与地址属于身份，和连接状态不是一回事。
const pageSub = computed(() => {
  const name = snapshot.value?.hostname || "—";
  const ip = snapshot.value?.localIp || "—";
  const net = snapshot.value?.networkName || "—";
  return net + " · " + name + " · " + ip;
});

// 「主控已连接 / 节点已连接」：两个平面各自的结论。
const controlText = computed(() =>
  snapshot.value?.controlConnected === true ? "已连接" : meshText.value,
);
const nodeText = computed(() => (snapshot.value?.reachable === true ? "已连接" : vpnText.value));

// 指标行第四格要挂单位，所以先拼成字符串。
const metricCells = computed(() => [
  {
    key: "online",
    label: "在线节点",
    value: known.value ? String(remote.value.length) : "—",
    note: !known.value ? TOPOLOGY_UNKNOWN_NOTE : localRow.value ? "另含本机 1 台" : "core 未运行",
  },
  {
    key: "direct",
    label: "直连",
    value: known.value ? String(directCount.value) : "—",
    note: !known.value ? TOPOLOGY_UNKNOWN_NOTE : directCount.value ? "全部 1 跳" : "暂无",
  },
  {
    key: "relay",
    label: "中继",
    value: known.value ? String(relayCount.value) : "—",
    note: !known.value
      ? TOPOLOGY_UNKNOWN_NOTE
      : relayCount.value
        ? "存在绕行路径"
        : directCount.value
          ? "全部直连"
          : "暂无",
    warn: known.value && relayCount.value > 0,
  },
  {
    key: "latency",
    label: "平均延迟",
    value: latency.value ? latencyNumber(latency.value.avg) + " ms" : "—",
    note: latency.value
      ? latencyRangeText(latency.value.min, latency.value.max)
      : known.value
        ? "暂无数据"
        : TOPOLOGY_UNKNOWN_NOTE,
  },
]);

// 可排序的字段，顺序即下拉里的顺序。
const sortKeys: { id: NodeSortKey; label: string }[] = [
  { id: "ip", label: "地址" },
  { id: "name", label: "节点" },
  { id: "latency", label: "延迟" },
  { id: "route", label: "路径" },
  { id: "proto", label: "协议" },
  { id: "nat", label: "NAT" },
  { id: "version", label: "版本" },
];
</script>
<template>
  <div class="view">
    <div v-if="restarting" class="notice strip">
      <span>正在安装新版本，完成后页面会自动刷新…</span>
    </div>
    <div
      v-if="update"
      class="notice strip"
      :class="update.kind === 'error' ? 'error' : update.kind === 'ready' ? 'info' : ''"
    >
      <span class="grow" :title="update.text">{{ update.text }}</span>
      <div class="end">
        <button
          v-if="update.kind === 'ready'"
          class="btn primary"
          type="button"
          @click="onApplyUpdate"
        >
          立即更新
        </button>
        <button v-if="update.kind === 'error'" class="btn" type="button" @click="onRetryUpdate">
          重试
        </button>
      </div>
    </div>

    <div class="dash">
      <div class="column scroll">
        <div class="page">
          <PageHead title="网络" :sub="pageSub">
            <template #actions>
              <button
                class="btn"
                type="button"
                :disabled="refreshing"
                title="立刻拉一次数据，不等下一次轮询"
                @click="onRefresh"
              >
                刷新
              </button>
              <button
                class="btn primary"
                type="button"
                :disabled="!snapshot?.localIp"
                @click="onCopy"
              >
                {{ copied && copied === snapshot?.localIp ? "已复制" : "复制地址" }}
              </button>
            </template>
          </PageHead>

          <div class="planes">
            <span class="plane" title="主控：心跳送达并拿到应答才算已连接">
              <i class="lamp" :class="meshLamp" />主控{{ controlText }}
            </span>
            <span class="plane" title="节点：数据面通不通，拿到地址后按控制面下发的探测点实测">
              <i class="lamp" :class="vpnLamp" />节点{{ nodeText }}
            </span>
          </div>

          <MetricRow :cells="metricCells" />

          <div class="list-head">
            <h2 class="list-title">节点</h2>
            <span class="list-count tnum">{{ nodeCount ?? "—" }}</span>
            <div class="segmented">
              <button type="button" :class="{ on: nodeTab === 'list' }" @click="nodeTab = 'list'">
                列表
              </button>
              <button
                type="button"
                :class="{ on: nodeTab === 'topology' }"
                @click="nodeTab = 'topology'"
              >
                拓扑
              </button>
            </div>
            <span class="grow" />
            <!-- 没有节点数据时排序无处可用，整组控件先不出现。 -->
            <template v-if="nodeTab === 'list' && nodeCount">
              <span class="head-sep" />
              <select v-model="sortKey" class="select" title="按哪一列排序">
                <option v-for="key in sortKeys" :key="key.id" :value="key.id">
                  {{ key.label }}
                </option>
              </select>
              <button
                type="button"
                class="sort-dir"
                :title="sortDirection === 'asc' ? '当前升序，点击改降序' : '当前降序，点击改升序'"
                @click="toggleDirection"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true" class="dir-icon">
                  <path
                    :d="sortDirection === 'asc' ? ICON_SORT_ASC : ICON_SORT_DESC"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.9"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
                {{
                  sortDirection === "asc"
                    ? sortKey === "latency"
                      ? "快 → 慢"
                      : "升序"
                    : sortKey === "latency"
                      ? "慢 → 快"
                      : "降序"
                }}
              </button>
            </template>
          </div>

          <div v-if="nodeTab === 'topology'" class="topo-wrap"><TopologyView /></div>

          <div v-else-if="!known" class="empty">
            <strong>{{ TOPOLOGY_UNKNOWN_TEXT }}</strong>
            <span>{{ TOPOLOGY_UNKNOWN_HINT }}</span>
          </div>

          <!-- 节点列表自成一块滚动区：只有它滚，页头、指标行与列表标题都固定。 -->
          <div v-else class="list nodes scroll">
            <!-- 本机行取自节点表里 pathKind 为 me 的那一行：表为空说明 core 没跑，
                此时不能拿快照兜出一行空壳，否则「0 个节点」的标题下会多出一行。 -->
            <div v-if="localRow" class="row quiet">
              <i class="lamp full" />
              <div class="main">
                <span class="name">{{ snapshot?.hostname || "—" }}</span>
                <span class="sub">
                  <span
                    class="ip"
                    :class="{ copied: copied === (localRow?.ip || snapshot?.localIp || '') }"
                    :title="
                      copied === (localRow?.ip || snapshot?.localIp || '')
                        ? '已复制'
                        : '点击复制地址'
                    "
                    role="button"
                    tabindex="0"
                    @click.stop="copyIp(localRow?.ip || snapshot?.localIp || '')"
                    @keydown.enter.stop="copyIp(localRow?.ip || snapshot?.localIp || '')"
                    >{{
                      copied === (localRow?.ip || snapshot?.localIp || "")
                        ? "已复制"
                        : localRow?.ip || snapshot?.localIp || "—"
                    }}</span
                  >
                  <span class="dot-sep">·</span>{{ joinOrDash(localRow?.tunnels) }}
                  <span class="dot-sep">·</span
                  >{{ localRow?.natType || snapshot?.natTypeUdp || "—" }}
                  <span class="dot-sep">·</span
                  >{{ localRow ? releaseVersion(localRow.version) : snapshot?.coreVersion || "—" }}
                </span>
              </div>
              <div class="end"><span class="tag accent">本机</span></div>
            </div>

            <div
              v-for="node in rows"
              :key="node.ip"
              class="node-item"
              :class="{ open: expanded === node.ip }"
            >
              <button
                type="button"
                class="row"
                :aria-expanded="expanded === node.ip"
                @click="toggleExpand(node.ip)"
              >
                <i class="lamp" :class="node.pathKind === 'relay' ? 'half' : 'full'" />
                <div class="main">
                  <span class="name">{{ node.hostname || node.ip }}</span>
                  <span class="sub">
                    <span
                      class="ip"
                      :class="{ copied: copied === node.ip }"
                      :title="copied === node.ip ? '已复制' : '点击复制地址'"
                      role="button"
                      tabindex="0"
                      @click.stop="copyIp(node.ip)"
                      @keydown.enter.stop="copyIp(node.ip)"
                      >{{ copied === node.ip ? "已复制" : node.ip }}</span
                    >
                    <span class="dot-sep">·</span>{{ joinOrDash(node.tunnels) }}
                    <span class="dot-sep">·</span>{{ node.natType || "—" }}
                    <span class="dot-sep">·</span>{{ releaseVersion(node.version) }}
                  </span>
                </div>
                <div class="end">
                  <span class="tag" :class="node.pathKind === 'relay' ? 'warn' : 'ok'">{{
                    pathText(node.pathKind)
                  }}</span>
                  <span class="lat num" :class="latencyClassOf(node)">{{
                    latencyText(node.latencyMs)
                  }}</span>
                  <svg class="chev" viewBox="0 0 24 24" aria-hidden="true">
                    <path
                      :d="ARROW_ICON"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.8"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    />
                  </svg>
                </div>
              </button>

              <!-- 行内展开：本机到该节点的这一条链路，路径在数据里已经有，直接画。 -->
              <div v-if="expanded === node.ip" class="node-detail">
                <RouteGraph
                  :node="node"
                  :local-name="snapshot?.hostname || '本机'"
                  :local-ip="snapshot?.localIp || ''"
                />
              </div>
            </div>

            <div v-if="!remote.length" class="list-empty">暂无节点数据。</div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
<style scoped>
.view {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.strip {
  border-radius: 0;
  border-left: 0;
  border-right: 0;
  border-top: 0;
}
.grow {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 主区单列：外层不跟着内容变高，滚动条只出现在节点列表里。 */
.dash {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.scroll {
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
}
/* 主区自己固定：页头、状态行、指标行、列表标题都不滚，只有节点列表滚。 */
.column {
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  gap: var(--s4);
  min-height: 0;
  padding: var(--s5) var(--s5) var(--s6);
}
.column > * {
  flex: none;
}
/* 内容列与服务端同一条：内边距 24/24/32，限宽 1320 居中，宽屏两侧留同样的空。 */
.page {
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  gap: var(--s4);
  min-height: 0;
  width: 100%;
  max-width: 1320px;
  margin: 0 auto;
}
.page > * {
  flex: none;
}
/*
  节点列表：内容少时按内容长（不撑满），内容多时封顶在主区剩余高度——
  上限用 flex 的剩余空间表达，不是写死像素。
*/
.page > .nodes {
  flex: 0 1 auto;
  min-height: 0;
  max-height: 100%;
}
/* 拓扑图吃掉主区剩余高度：它本来就是"越大越好"的一块，与列表不同。 */
.page > .topo-wrap {
  flex: 1 1 auto;
  min-height: 0;
}

/* 两个平面紧跟页头：它们是本页第二个要回答的问题，比指标更靠上。 */
.planes {
  display: flex;
  align-items: center;
  gap: var(--s4);
  margin-top: calc(-1 * var(--s2));
  color: var(--muted);
  font-size: var(--fs-sm);
}
.plane {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;
}

.list-head {
  display: flex;
  align-items: center;
  gap: var(--s2);
  margin-top: var(--s1);
}
.list-title {
  margin: 0;
  color: var(--ink-2);
  font-size: var(--fs-sm);
  font-weight: 600;
}
.list-count {
  color: var(--faint);
  font-size: var(--fs-xs);
}
/* 列表标题行右端的两个下拉：字段与方向各一个，宽度按内容自适应。 */
.head-sep {
  flex: none;
  width: 1px;
  height: 16px;
  margin: 0 var(--s2);
  background: var(--line);
}
.select {
  flex: none;
  height: 26px;
  padding: 0 6px;
  min-width: 74px;
  border: 1px solid var(--line);
  border-radius: var(--r1);
  background: var(--card);
  color: var(--ink-2);
  font: inherit;
  font-size: var(--fs-xs);
  cursor: pointer;
}
.select:hover {
  border-color: var(--faint);
}
.select:focus {
  outline: none;
  border-color: var(--accent);
}

/* 升降序是一个切换按钮：图标与文案同时表明当前方向，点一下翻过去。 */
.sort-dir {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex: none;
  height: 26px;
  padding: 0 8px;
  border: 1px solid var(--line);
  border-radius: var(--r1);
  background: var(--card);
  color: var(--ink-2);
  font-size: var(--fs-xs);
  cursor: pointer;
}
.sort-dir:hover {
  border-color: var(--faint);
}
.dir-icon {
  width: 13px;
  height: 13px;
  color: var(--muted);
}

/* 节点行：主名的副行是「地址 · 协议 · NAT · 版本」，地址本身可点复制。 */
/* 列表按内容长、超过上限才出滚动条，横向撑满主区宽；上限由 .column>.nodes 的 max-height 给。 */
.nodes {
  display: block;
  width: 100%;
  overflow-y: auto;
  scrollbar-gutter: stable;
}

/* 整行是一个按钮：点哪儿都展开，行内地址那一段单独拦下点击去复制。 */
.nodes .row {
  padding: 9px 12px;
  flex: none;
  width: 100%;
  border: 0;
  background: none;
  text-align: left;
  font: inherit;
  cursor: pointer;
  transition: background var(--t);
}
.nodes .row:hover {
  background: var(--disc);
}
.nodes .row:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
}
/* 本机行的浅底由 .row.quiet 给，但上面那条 background:none 会盖掉它，这里补回来。 */
.nodes .row.quiet {
  background: var(--wash);
}
/* 本机行与第一个节点之间也要有线：节点之间的线由 .node-item+.node-item 画，
   而第一个节点前面是本机行，不属于这条规则。 */
.nodes > .row + .node-item {
  border-top: 1px solid var(--hair);
}
.node-item + .node-item {
  border-top: 1px solid var(--hair);
}
.node-item .row {
  border-top: 0;
}
.node-item.open .row {
  background: var(--disc);
}
.node-item .chev {
  transition: transform var(--t);
}
.node-item.open .chev {
  transform: rotate(90deg);
}

/* 展开面板：与主区同一个底色，靠左侧一条竖轨和行连起来。 */
.node-detail {
  border-top: 1px solid var(--hair);
  background: var(--wash);
  box-shadow: inset 3px 0 0 var(--accent-edge);
}
.ip {
  margin: 0 -3px;
  padding: 0 3px;
  border-radius: 4px;
  cursor: pointer;
  transition:
    background var(--t),
    color var(--t);
  outline: none;
}
.ip:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}
.ip:hover {
  background: var(--disc);
  color: var(--ink);
}
.ip.copied {
  color: var(--ok);
}
.chev {
  flex: none;
  width: 16px;
  height: 16px;
  color: var(--faint);
}
.row:hover .chev {
  color: var(--muted);
}

.list-empty {
  padding: 14px 12px;
  color: var(--faint);
  font-size: var(--fs-sm);
}
.page > .empty {
  flex: 1 1 auto;
  min-height: 0;
}

.topo-wrap {
  display: flex;
  flex: 1 1 auto;
  min-height: 320px;
  border: 1px solid var(--line);
  border-radius: var(--r3);
  overflow: hidden;
}

/* 窗口窄一档时主区内边距收一档，断点与服务端 .content 一致（880）；侧栏宽度由 App 的网格给。 */
@media (max-width: 880px) {
  .column {
    padding: var(--s4);
  }
}
</style>
