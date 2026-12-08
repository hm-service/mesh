<script setup lang="ts">
import { computed, ref } from "vue";
import { useClient } from "../client";
import { useManualRefresh } from "../refresh";
import PageHead from "../components/PageHead.vue";
import { clockTime, errorMessage, latencyClass } from "../format";
import type { ServiceGroup, ServiceItem } from "../api/types";

// 服务页：清单来自控制面心跳，探测在本机做（引擎 5 秒一轮）。这里只渲染，不发请求——
// 展示与取数分开，手动刷新走全局的 refresh。
const { services } = useClient();
const copied = ref("");
const copyError = ref("");
// 手动刷新：refresh(true) 会排在在途请求后面再拉一次，不等下一个 5 秒窗口。
const { busy, run: onRefresh } = useManualRefresh();

// 分组来自清单本身：组的顺序就是控制面写的顺序，面板不重排。
const groups = computed<ServiceGroup[]>(() => services.value?.groups ?? []);
const items = computed<ServiceItem[]>(() => groups.value.flatMap((group) => group.items));
const total = computed(() => items.value.length);

// 四种状态一次数清：汇总行与行内标签都从这里取，不各算一遍。
const counts = computed(() => {
  const tally = { online: 0, unexpected: 0, offline: 0, probing: 0 };
  for (const item of items.value) tally[item.state] += 1;
  return tally;
});

// 整页结论：有离线是红、只有非 2xx 是黄、还在探测是主色呼吸，与顶部状态灯同一套四档。
const verdictLamp = computed(() => {
  if (counts.value.offline) return "none";
  if (counts.value.unexpected) return "half";
  if (counts.value.probing) return "pending";
  return "full";
});

// 一句话说完「现在能不能用」，计数只在出问题时才拆开写。
const verdict = computed(() => {
  const tally = counts.value;
  if (!total.value) return "";
  if (tally.online === total.value) return "全部 " + total.value + " 项正常";
  // 一轮还没有任何结果：说「正在探测」比「0 项正常」诚实。
  if (tally.probing === total.value) return "正在探测 " + total.value + " 项";
  // 一项都不正常时不写「0 项正常」，只列坏的那几档。
  const parts: string[] = tally.online ? [tally.online + " 项正常"] : [];
  if (tally.unexpected) parts.push(tally.unexpected + " 项异常");
  if (tally.offline) parts.push(tally.offline + " 项离线");
  if (tally.probing) parts.push(tally.probing + " 项探测中");
  return parts.join(" · ");
});

const interval = computed(() =>
  Math.max(1, Math.round((services.value?.intervalMs ?? 5000) / 1000)),
);
const timeout = computed(() => Math.max(1, Math.round((services.value?.timeoutMs ?? 2000) / 1000)));

// 探测停住时页面上的结论就是旧数据。三轮没有新结果就明说它旧了——
// 不能拿几分钟前的「全部正常」当现在。
const stalled = computed(() => {
  const at = services.value?.probedAt ?? 0;
  if (!at) return 0;
  const gap = Math.round(Date.now() / 1000 - at);
  return gap > 3 * interval.value ? gap : 0;
});

const probed = computed(() => {
  const at = services.value?.probedAt ?? 0;
  if (!at) return "还没有探测";
  const stamp = "最近一轮 " + clockTime(at);
  return stalled.value ? stamp + " · " + stalled.value + " 秒没有新结果" : stamp;
});

// 页头副行只讲探测口径；结论与新鲜度在下面那一行。没有清单时不讲口径——没有东西可探。
const subtitle = computed(() => {
  if (!total.value) return "";
  return "从本机探测 · 每 " + interval.value + " 秒一轮 · 单目标超时 " + timeout.value + " 秒";
});

// 行内只给三种标签：正常由绿灯与延迟说话，不再写一遍「在线」。
// 异常一定是 http 收到了非 2xx（tcp / a2s / quake3 只会是离线），带上状态码才说得清原因。
function stateTag(item: ServiceItem): { text: string; cls: string } | null {
  if (item.state === "unexpected") {
    return {
      text: item.statusCode === undefined ? "异常" : "异常 " + item.statusCode,
      cls: "warn",
    };
  }
  if (item.state === "offline") return { text: "离线", cls: "danger" };
  // 探测中是过渡态：用主色胶囊，与呼吸的灯同一个颜色，不占告警色。
  if (item.state === "probing") return { text: "探测中", cls: "accent" };
  return null;
}

// 灯与标签共用同一套色：正常绿、异常黄、离线红、探测中呼吸的主色。
function lampOf(item: ServiceItem): string {
  if (item.state === "online") return "full";
  if (item.state === "unexpected") return "half";
  if (item.state === "offline") return "none";
  return "pending";
}

// 引擎给的延迟是整数毫秒，不需要小数。
function latencyOf(item: ServiceItem): string {
  return typeof item.latencyMs === "number" ? item.latencyMs + " ms" : "—";
}

// 颜色类名带 latency- 前缀：页面里已有别的 .unknown / .full，裸用会串到它们身上。
// 只有正常的条目才按快慢上色：一行已经写了「异常」「离线」时，旁边再挂一个绿色的
// 6 ms 会让人以为这一行没事。
function latencyClassOf(item: ServiceItem): string {
  if (item.state !== "online") return "latency-plain";
  return "latency-" + latencyClass(item.latencyMs);
}

// http 的地址自己带协议，再写一遍 protocol 就是同一个事实说两次。
function showProtocol(item: ServiceItem): boolean {
  return !(item.protocol === "http" && /^https?:\/\//i.test(item.address));
}

// 地址上那个小记号只说明点它会发生什么：打开、复制、已复制。
function addressMark(item: ServiceItem): string {
  if (copied.value === item.id) return "✓";
  return item.action === "open" ? "↗" : "⧉";
}

// 地址点击按 action 决定：open 交给浏览器，copy 复制到剪贴板。
async function activate(item: ServiceItem): Promise<void> {
  if (item.action === "open") {
    window.open(item.address, "_blank", "noopener");
    return;
  }
  try {
    await navigator.clipboard.writeText(item.address);
    copyError.value = "";
    copied.value = item.id;
    window.setTimeout(() => {
      if (copied.value === item.id) copied.value = "";
    }, 1200);
  } catch (err) {
    copyError.value = "复制失败：" + errorMessage(err);
  }
}
</script>

<template>
  <div class="view">
    <div class="page">
      <PageHead title="服务" :sub="subtitle">
        <template #actions>
          <button
            class="btn"
            type="button"
            :disabled="busy"
            title="立刻取一次探测结果，不等下一轮"
            @click="onRefresh"
          >
            刷新
          </button>
        </template>
      </PageHead>

      <div v-if="copyError" class="notice error">{{ copyError }}</div>

      <!-- 结论行：先说整页的话，再让行自己说话。 -->
      <div v-if="total" class="verdict">
        <i class="lamp" :class="verdictLamp" />
        <span>{{ verdict }}</span>
        <span class="meta num" :class="{ warn: stalled > 0 }">{{ probed }}</span>
      </div>

      <!-- 一个卡片装下所有分组：组名是卡片里的分隔带，滚起来吸顶。 -->
      <div v-if="total" class="list services">
        <template v-for="group in groups" :key="group.category">
          <div class="group-head">{{ group.category }}</div>
          <div v-for="item in group.items" :key="item.id" class="row">
            <i class="lamp" :class="lampOf(item)" />
            <div class="main">
              <span class="name">{{ item.name }}</span>
              <span class="sub">
                <button
                  class="addr"
                  type="button"
                  :class="{ done: copied === item.id }"
                  :title="
                    item.address + '\n' + (item.action === 'open' ? '在浏览器打开' : '点击复制地址')
                  "
                  @click="activate(item)"
                >
                  <span class="addr-text">{{ item.address }}</span>
                  <span class="act-mark">{{ addressMark(item) }}</span>
                </button>
                <template v-if="showProtocol(item)">
                  <span class="dot-sep">·</span><span class="proto">{{ item.protocol }}</span>
                </template>
              </span>
            </div>
            <div class="end">
              <span v-if="stateTag(item)" class="tag" :class="stateTag(item)?.cls">{{
                stateTag(item)?.text
              }}</span>
              <span class="lat num" :class="latencyClassOf(item)">{{ latencyOf(item) }}</span>
            </div>
          </div>
        </template>
      </div>

      <div v-else class="empty">
        <strong>控制面还没有下发服务清单</strong>
        <span
          >清单随心跳下发（每 30
          秒一次）。管理员在控制台配置「服务」后，这里会自动出现并开始探测。</span
        >
      </div>
    </div>
  </div>
</template>

<style scoped>
/* 页面本身不滚：页头、结论行固定，只有服务清单滚。 */
.view {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.page {
  flex: 1 1 auto;
  min-height: 0;
  width: 100%;
  max-width: 1320px;
  margin: 0 auto;
  padding: var(--s5) var(--s5) var(--s6);
}

/* 结论行紧跟页头：它是本页第二个要回答的问题，比任何一块都靠前。 */
.verdict {
  display: flex;
  align-items: center;
  gap: var(--s2);
  margin-top: calc(-1 * var(--s2));
  color: var(--ink-2);
  font-size: var(--fs-sm);
}
.verdict .meta {
  margin-left: auto;
  color: var(--faint);
  font-size: var(--fs-xs);
  white-space: nowrap;
}
.verdict .meta.warn {
  color: var(--warn);
}

/* 清单按内容长，超过剩余高度才滚；横向撑满主区。
   不留 scrollbar-gutter：分组带是通长的底色，常驻的滚动条槽会在它右侧留一条空白。 */
.services {
  flex: 0 1 auto;
  min-height: 0;
  overflow-y: auto;
}

/* 分组名是一条分隔带：比行名弱，又比行内的次要文字强，滚起来吸在卡片顶边。 */
.group-head {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: 7px 12px;
  border-top: 1px solid var(--line);
  background: var(--disc);
  color: var(--ink-2);
  font-size: var(--fs-sm);
  font-weight: 600;
}
.group-head:first-child {
  border-top: 0;
}

/* 地址可点：悬停给底，末尾的小记号说明点是打开还是复制。
   地址过长时收成省略号，末尾的记号与协议不被挤掉。 */
.sub {
  display: flex;
  align-items: baseline;
  min-width: 0;
}
.addr {
  display: flex;
  align-items: baseline;
  min-width: 0;
  max-width: 100%;
  margin: 0 -3px;
  padding: 0 3px;
  border: 0;
  border-radius: 4px;
  background: none;
  color: var(--ink-2);
  font: inherit;
  cursor: pointer;
  transition:
    background var(--t),
    color var(--t);
}
.addr-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--mono);
}
.addr:hover {
  background: var(--disc);
  color: var(--ink);
}
.addr:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}
.addr.done {
  color: var(--ok);
}
.act-mark {
  flex: none;
  margin-left: 5px;
  color: var(--faint);
  font-size: 10px;
}
.addr:hover .act-mark,
.addr.done .act-mark {
  color: currentColor;
}
.proto {
  flex: none;
}

/* 清单为空时占满剩下的一片，别让提示挤在页头下面一行。 */
.page > .empty {
  flex: 1 1 auto;
  min-height: 0;
}

/* 窄一档：只收边距，结构不变；断点与服务端 .content 一致（880）。 */
@media (max-width: 880px) {
  .page {
    padding: var(--s4);
  }
}
</style>
