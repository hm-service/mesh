<script setup lang="ts">
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import BrandMark from "./BrandMark.vue";
import NavIcon from "./NavIcon.vue";
import { reconnectAction, setActionError, useClient } from "../client";
import {
  faultOf,
  faultText,
  latencyNumber,
  overallState,
  overallText,
  publicIpText,
  TOPOLOGY_UNKNOWN_TEXT,
} from "../format";
import type { View } from "../api/types";

// 左侧导航：品牌、本机身份、五个板块、连接动作。整块面板只有这里回答
// 「我是谁、连上没有、旁边有哪些页」；运行细节（core 版本、心跳、配置 hash）
// 不在这里，去运行信息页看——侧栏只放一眼要用的几件事。
const { snapshot, nodes, services } = useClient();

const overall = computed(() =>
  overallState(snapshot.value?.controlConnected, snapshot.value?.reachable),
);
const fault = computed(() =>
  faultOf(snapshot.value?.status, snapshot.value?.controlConnected, snapshot.value?.reachable),
);

// 灯与文字是同一份判据：整体状态由主控面与数据面组合得出，这里只负责配色。
const lamp = computed(() => {
  if (fault.value) return "none";
  if (overall.value === "full") return "full";
  if (overall.value === "control" || overall.value === "vpn") return "half";
  if (overall.value === "pending") return "pending";
  return "none";
});
const stateText = computed(() =>
  fault.value ? faultText(fault.value) : overallText(overall.value),
);
const stateTone = computed(() => {
  if (lamp.value === "full") return "ok";
  if (lamp.value === "pending") return "pending";
  if (lamp.value === "none") return "danger";
  return "warn";
});

const hostname = computed(() => snapshot.value?.hostname || "—");
const localIp = computed(() => snapshot.value?.localIp || "—");
const networkName = computed(() => snapshot.value?.networkName || "—");

// 公网 IP 与 NAT 来自 core 的 STUN 探测，措辞与运行信息页同源（format.ts）。
const publicIp = computed(() => publicIpText(snapshot.value));
const natType = computed(() => snapshot.value?.natTypeUdp || "—");

// 侧栏的数字与延迟只来自已取到的节点表：首次刷新无论停在哪个板块都会取一次
// dashboard（见 client.ts），之后只在网络页刷新，其余板块显示最近一次的结果。
const remote = computed(() => (nodes.value ?? []).filter((node) => node.pathKind !== "me"));
const serviceCount = computed(() =>
  (services.value?.groups ?? []).reduce((total, group) => total + group.items.length, 0),
);

const latency = computed(() => {
  const values = remote.value
    .map((node) => node.latencyMs)
    .filter((value): value is number => typeof value === "number" && Number.isFinite(value));
  if (!values.length) return null;
  const sum = values.reduce((total, value) => total + value, 0);
  return { avg: sum / values.length };
});

const meta = computed(() => {
  if (nodes.value === null) return TOPOLOGY_UNKNOWN_TEXT;
  const parts = [remote.value.length + " 台在线"];
  if (latency.value) parts.push(latencyNumber(latency.value.avg) + " ms 平均延迟");
  return parts.join(" · ");
});

// 地址行点击即复制：内网与公网两个地址是侧栏里唯一会被抄走的值。
const copied = ref<"" | "local" | "public">("");

async function onCopy(value: string, key: "local" | "public"): Promise<void> {
  if (!value || value === "—") return;
  try {
    await navigator.clipboard.writeText(value);
    copied.value = key;
    window.setTimeout(() => {
      if (copied.value === key) copied.value = "";
    }, 1200);
  } catch {
    setActionError("复制失败：浏览器拒绝了剪贴板访问");
  }
}

interface NavItem {
  id: View;
  label: string;
  count?: string;
}

const items = computed<NavItem[]>(() => [
  { id: "network", label: "网络", count: nodes.value === null ? "" : String(remote.value.length) },
  { id: "service", label: "服务", count: services.value ? String(serviceCount.value) : "" },
  { id: "log", label: "日志" },
  { id: "runtime", label: "运行信息" },
  { id: "config", label: "设置" },
]);
</script>

<template>
  <aside class="nav">
    <div class="brand">
      <BrandMark :size="24" />
      <span class="name">Mesh</span>
      <small>客户端</small>
    </div>

    <section class="idcard">
      <div class="id-top">
        <i class="lamp" :class="lamp" />
        <span class="st" :class="stateTone">{{ stateText }}</span>
        <span class="pin">本机</span>
      </div>
      <div class="id-name" :title="hostname">{{ hostname }}</div>
      <div class="id-net" :title="networkName">{{ networkName }}</div>
      <dl class="id-grid">
        <dt>内网</dt>
        <dd
          class="copy"
          :class="{ done: copied === 'local' }"
          :title="'点击复制 ' + localIp"
          @click="onCopy(localIp, 'local')"
        >
          {{ copied === "local" ? "已复制" : localIp }}
        </dd>
        <dt>公网</dt>
        <dd
          class="copy"
          :class="{ done: copied === 'public' }"
          :title="'点击复制 ' + publicIp"
          @click="onCopy(publicIp, 'public')"
        >
          {{ copied === "public" ? "已复制" : publicIp }}
        </dd>
        <dt>NAT</dt>
        <dd :title="natType">{{ natType }}</dd>
      </dl>
    </section>

    <nav class="nav-list">
      <RouterLink v-for="item in items" :key="item.id" :to="{ name: item.id }" class="item">
        <span class="ic"><NavIcon :id="item.id" /></span>
        <span class="tx"
          ><b>{{ item.label }}</b></span
        >
        <span v-if="item.count" class="cnt">{{ item.count }}</span>
      </RouterLink>
    </nav>

    <div class="foot">
      <button class="btn" type="button" @click="reconnectAction">重新连接</button>
      <div class="meta">{{ meta }}</div>
    </div>
  </aside>
</template>

<style scoped>
.nav {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--card);
  border-right: 1px solid var(--line);
}
.brand {
  flex: none;
  height: var(--appbar-desktop);
  display: flex;
  align-items: center;
  gap: var(--s2);
  padding: 0 var(--s4);
}
.name {
  font-size: var(--fs-md);
  font-weight: 600;
  letter-spacing: 0.01em;
}
/* 品牌行右端是类型标识（服务端是「控制面」），与 .brand 的 gap 一并管间距。 */
.brand small {
  color: var(--muted);
  font-weight: 400;
  font-size: var(--fs-sm);
}

/* 身份卡：整块面板唯一常驻的身份摘要，只放头像要用的四件事。 */
.idcard {
  margin: 0 var(--s3) var(--s3);
  padding: var(--s3);
  background: var(--disc);
  border-radius: var(--r3);
}
.id-top {
  display: flex;
  align-items: center;
  gap: var(--s2);
  font-size: var(--fs-xs);
  color: var(--muted);
}
.st {
  font-weight: 600;
}
.st.ok {
  color: var(--ok);
}
.st.warn {
  color: var(--warn);
}
.st.danger {
  color: var(--danger);
}
.st.pending {
  color: var(--accent);
}
.pin {
  margin-left: auto;
  padding: 1px 6px;
  border-radius: var(--r-pill);
  background: var(--card);
  color: var(--faint);
  font-size: var(--fs-xs);
}
.id-name {
  margin-top: var(--s2);
  font-size: var(--fs-md);
  font-weight: 600;
  line-height: 1.35;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.id-net {
  margin-top: 2px;
  display: flex;
  align-items: center;
  gap: 5px;
  color: var(--muted);
  font-size: var(--fs-xs);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.mono {
  font-family: var(--mono);
}
.sep {
  color: var(--faint);
}
.id-grid {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 6px var(--s3);
  margin: var(--s3) 0 0;
  padding-top: var(--s3);
  border-top: 1px solid var(--line);
  font-size: var(--fs-xs);
}
.id-grid dt {
  color: var(--faint);
}
.id-grid dd {
  margin: 0;
  color: var(--ink-2);
  text-align: right;
  font-family: var(--mono);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
/* 内网与公网两个地址可点：悬停提亮，复制成功后短暂换成「已复制」。 */
.id-grid dd.copy {
  cursor: pointer;
  transition: color var(--t);
}
.id-grid dd.copy:hover {
  color: var(--accent);
}
.id-grid dd.copy.done {
  color: var(--ok);
}

/* 导航：一行一块，图标在浅底方块里；选中只换底色与图标色，形状不变。 */
.nav-list {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 0 var(--s3);
}
.item {
  display: flex;
  align-items: center;
  gap: var(--s3);
  padding: var(--s2) 10px;
  border-radius: var(--r2);
  color: var(--ink-2);
  text-decoration: none;
  transition: background var(--t);
}
.item:hover {
  background: var(--disc);
}
.item.router-link-active {
  background: var(--accent-weak);
}
.ic {
  flex: none;
  width: 32px;
  height: 32px;
  display: grid;
  place-items: center;
  border-radius: var(--r2);
  background: var(--disc);
  color: var(--muted);
}
.item.router-link-active .ic {
  background: var(--card);
  color: var(--accent);
}
.tx {
  min-width: 0;
  flex: 1;
}
.tx b {
  display: block;
  font-size: var(--fs);
  font-weight: 600;
  color: var(--ink);
}
.cnt {
  flex: none;
  color: var(--faint);
  font-size: var(--fs-xs);
  font-variant-numeric: tabular-nums;
}
.item.router-link-active .cnt {
  color: var(--accent);
}

.foot {
  flex: none;
  margin-top: auto;
  padding: var(--s3) var(--s3) var(--s4);
  border-top: 1px solid var(--hair);
  display: flex;
  flex-direction: column;
  gap: var(--s2);
}
.foot .btn {
  width: 100%;
}
.meta {
  color: var(--faint);
  font-size: var(--fs-xs);
  text-align: center;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
