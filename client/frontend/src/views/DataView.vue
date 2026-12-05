<script setup lang="ts">
import { computed, ref } from "vue";
import { applyUpdate, reconnect, refresh, setActionError, useClient } from "../client";
import { navigate } from "../router";
import MetricRow from "../components/MetricRow.vue";
import PageHead from "../components/PageHead.vue";
import RouteGraph from "../components/RouteGraph.vue";
import {
  clockTime,
  dateTime,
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

// 两个平面各自的三态。判据在引擎里（control_state / reachable），面板只负责把它
// 说成人话：主控面是与控制面通不通，数据面是 VPN 通不通。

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
const directCount = computed(() => remote.value.filter((node) => node.pathKind === "direct").length);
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

// core 本代的运行时长；轮询每次都会换掉 snapshot 引用，所以它会跟着走。
const uptime = computed(() => {
  const started = snapshot.value?.coreStartedAt ?? 0;
  if (!started) return "—";
  const seconds = Math.max(0, Math.floor(Date.now() / 1000) - started);
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (hours > 0) return hours + "h " + minutes + "m";
  if (minutes > 0) return minutes + "m";
  return seconds + "s";
});

const serverHost = computed(() => (snapshot.value?.serverUrl ?? "").replace(/^https?:\/\//, ""));

// 「本机身份」：认证方式只有两种来源，正式节点用节点私钥，其余用控制面签发的凭据。
const AUTH_TEXT: Record<string, string> = { formal: "节点私钥", credential: "凭据" };

const authMode = computed(() => snapshot.value?.authMode ?? "");
const authText = computed(() => AUTH_TEXT[authMode.value] ?? "—");
const authHint = computed(() => {
  if (authMode.value === "formal") return "正式节点：配置里有 network_secret，身份是 secure_mode 的节点私钥";
  if (authMode.value === "credential") return "凭据节点：身份是控制面签发的凭据（config/credential.json）";
  return "还没有身份：未注册，或配置与凭据都还没下发";
});

// 正式节点没有凭据，这一行整行不显示；凭据节点还没记下过期时刻时如实写「未知」。
// 平时显示粗粒度的「x 天后 / x 小时后 / x 分钟后」，完整时刻挂在 tooltip 上；
// 右栏窄，把绝对时间常驻在那里会把这一行挤成两行。
const credential = computed(() => {
  if (authMode.value !== "credential") return null;
  const at = snapshot.value?.credentialExpiry ?? 0;
  if (!at) {
    return { text: "未知", full: "", warn: false, hint: "旧版本的凭据文件里没有记这一项，控制面下次签发时补上", fine: 0 };
  }
  const now = Date.now() / 1000;
  const left = at - now;
  if (left <= 0) {
    return { text: "已过期", full: dateTime(at), warn: true, hint: "凭据已过期，控制面下次签发时会换新", fine: 0 };
  }
  // 越近越细：超过两天按天、超过两小时按小时、其余按分钟——分钟是能显示的最小粒度。
  const days = Math.floor(left / 86400);
  const hours = Math.floor(left / 3600);
  const minutes = Math.max(1, Math.floor(left / 60));
  const text = days >= 2 ? days + " 天后" : hours >= 2 ? hours + " 小时后" : minutes + " 分钟后";
  return { text, full: dateTime(at), warn: false, hint: "控制面给出的凭据过期时刻", fine: days >= 2 ? 0 : hours >= 2 ? 1 : 2 };
});

// 点击把相对时间换成完整时刻，再点回相对；只有细粒度（天以内）才值得看全。
const credentialExact = ref(false);
const credentialText = computed(() => {
  const item = credential.value;
  if (!item) return "";
  return credentialExact.value && item.full ? item.full : item.text;
});

// 公网 IP 与 NAT 类型来自 core 的 STUN 探测：多台机器各自看到自己的出口地址，
// 排查打洞失败时要看这一项。core 刚起来那几秒还没探完，如实显示"探测中"。
const publicIpText = computed(() => {
  const ips = snapshot.value?.publicIps ?? [];
  if (ips.length) return ips.join(" / ");
  return snapshot.value?.coreRunning ? "探测中" : "—";
});

const publicHint = computed(() => {
  const ips = snapshot.value?.publicIps ?? [];
  if (ips.length) return "STUN 报回来的本机公网出口地址";
  return snapshot.value?.coreRunning ? "core 正在向 STUN 查询出口地址" : "core 未运行";
});

const natHint = computed(() => {
  const udp = snapshot.value?.natTypeUdp || "未知";
  const tcp = snapshot.value?.natTypeTcp || "未知";
  return "STUN 判定的 NAT 类型（UDP / TCP 分别为 " + udp + " / " + tcp + "）；Unknown 表示探测未完成或 STUN 服务器不足两个";
});

const configUpdatedAt = computed(() => snapshot.value?.configUpdatedAt ?? 0);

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
const refreshing = ref(false);

async function onRefresh(): Promise<void> {
  refreshing.value = true;
  try {
    await refresh(true);
  } finally {
    refreshing.value = false;
  }
}

async function onReconnect(): Promise<void> {
  try {
    await reconnect();
  } catch (err) {
    setActionError("重新连接失败: " + errorMessage(err));
  }
}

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

// 面板地址就是当前页面，浏览器已经给了。
const panelHost = window.location.host;

// 顶部更新提示条：state 为空表示没有可更新的版本。
const update = computed(() => {
  const current = snapshot.value;
  if (!current || !current.updateState) return null;
  const name = current.updateVersion ? " " + current.updateVersion : "";
  if (current.updateState === "downloading") return { kind: "busy" as const, text: "正在下载新版本" + name + "…" };
  if (current.updateState === "ready") return { kind: "ready" as const, text: "新版本" + name + " 已就绪，更新后客户端会重启（网络中断几秒）" };
  // 还会自己再试：传输失败没满一轮、内容失败没满上限。文案由后端带计数拼好，
  // 这里只负责不让它看起来像坏了——不给「重试」按钮，等下一拍心跳。
  if (current.updateState === "retrying") return { kind: "busy" as const, text: "新版本" + name + " " + current.updateError };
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

// 本机身份里的「运行」一栏：条目顺序固定；可选字段（加密算法）另外单独判断。
const runtimeRows = computed(() => [
  { key: "core-version", label: "core 版本", value: snapshot.value?.coreVersion || "—", title: snapshot.value?.coreVersion || "" },
  { key: "core-proc", label: "core 进程", value: snapshot.value?.coreRunning ? "运行中" : "未运行", title: "" },
  { key: "uptime", label: "已运行", value: uptime.value, title: "" },
  { key: "heartbeat", label: "最近心跳", value: clockTime(snapshot.value?.lastHeartbeat ?? 0), title: "" },
  { key: "server", label: "服务端", value: serverHost.value || "—", title: snapshot.value?.serverUrl || "" },
  { key: "hash", label: "配置 hash", value: snapshot.value?.configHash ? snapshot.value.configHash.slice(0, 12) : "—", title: snapshot.value?.configHash || "" },
  { key: "config-at", label: "配置更新", value: dateTime(configUpdatedAt.value), title: "config/config.toml 的最后修改时间" },
  { key: "app", label: "客户端", value: snapshot.value?.appVersion || "—", title: "" },
  { key: "panel", label: "面板", value: panelHost, title: panelHost },
]);

// 加密算法是可选字段：配置里没写就没有这一行。
const encryption = computed(() => snapshot.value?.encryption || "");

// 两个平面各自的灯与文案：灯色与整体状态共用同一套 .lamp 类。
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

// 「主控已连接 / 节点已连接」：两个平面各自的结论，取代原来那行「主控面 通」的小字。
const controlText = computed(() => (snapshot.value?.controlConnected === true ? "已连接" : meshText.value));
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
    note: latency.value ? latencyRangeText(latency.value.min, latency.value.max) : known.value ? "暂无数据" : TOPOLOGY_UNKNOWN_NOTE,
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
    <div v-if="update" class="notice strip" :class="update.kind === 'error' ? 'error' : update.kind === 'ready' ? 'info' : ''">
      <span class="grow" :title="update.text">{{ update.text }}</span>
      <div class="end">
        <button v-if="update.kind === 'ready'" class="btn primary" type="button" @click="onApplyUpdate">立即更新</button>
        <button v-if="update.kind === 'error'" class="btn" type="button" @click="onRetryUpdate">重试</button>
      </div>
    </div>

    <div class="dash">
      <div class="column scroll">
          <PageHead title="网络" :sub="pageSub">
            <template #actions>
              <button class="btn" type="button" :disabled="refreshing" title="立刻拉一次数据，不等下一次轮询" @click="onRefresh">刷新</button>
              <button class="btn" type="button" @click="onReconnect">重新连接</button>
              <button class="btn" type="button" :disabled="!snapshot?.localIp" @click="onCopy">
                {{ copied && copied === snapshot?.localIp ? "已复制" : "复制地址" }}
              </button>
              <button class="btn primary" type="button" @click="navigate('config')">打开设置</button>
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
            <span class="list-count tnum">{{ nodeCount ?? '—' }}</span>
            <div class="segmented">
              <button type="button" :class="{ on: nodeTab === 'list' }" @click="nodeTab = 'list'">列表</button>
              <button type="button" :class="{ on: nodeTab === 'topology' }" @click="nodeTab = 'topology'">拓扑</button>
            </div>
            <span class="grow" />
            <!-- 没有节点数据时排序无处可用，整组控件先不出现。 -->
            <template v-if="nodeTab === 'list' && nodeCount">
              <span class="head-sep" />
              <select v-model="sortKey" class="select" title="按哪一列排序">
                <option v-for="key in sortKeys" :key="key.id" :value="key.id">{{ key.label }}</option>
              </select>
              <button
                type="button"
                class="sort-dir"
                :title="sortDirection === 'asc' ? '当前升序，点击改降序' : '当前降序，点击改升序'"
                @click="toggleDirection"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true" class="dir-icon">
                  <path :d="sortDirection === 'asc' ? ICON_SORT_ASC : ICON_SORT_DESC" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                {{ sortDirection === 'asc' ? (sortKey === 'latency' ? '快 → 慢' : '升序') : (sortKey === 'latency' ? '慢 → 快' : '降序') }}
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
                <span class="name">{{ snapshot?.hostname || '—' }}</span>
                <span class="sub">
                  <span
                    class="ip"
                    :class="{ copied: copied === (localRow?.ip || snapshot?.localIp || '') }"
                    :title="copied === (localRow?.ip || snapshot?.localIp || '') ? '已复制' : '点击复制地址'"
                    role="button"
                    tabindex="0"
                    @click.stop="copyIp(localRow?.ip || snapshot?.localIp || '')"
                    @keydown.enter.stop="copyIp(localRow?.ip || snapshot?.localIp || '')"
                  >{{ copied === (localRow?.ip || snapshot?.localIp || '') ? '已复制' : localRow?.ip || snapshot?.localIp || '—' }}</span>
                  <span class="dot-sep">·</span>{{ joinOrDash(localRow?.tunnels) }}
                  <span class="dot-sep">·</span>{{ localRow?.natType || snapshot?.natTypeUdp || '—' }}
                  <span class="dot-sep">·</span>{{ localRow ? releaseVersion(localRow.version) : snapshot?.coreVersion || '—' }}
                </span>
              </div>
              <div class="end"><span class="tag accent">本机</span></div>
            </div>

            <div v-for="node in rows" :key="node.ip" class="node-item" :class="{ open: expanded === node.ip }">
              <button type="button" class="row" :aria-expanded="expanded === node.ip" @click="toggleExpand(node.ip)">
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
                    >{{ copied === node.ip ? '已复制' : node.ip }}</span>
                    <span class="dot-sep">·</span>{{ joinOrDash(node.tunnels) }}
                    <span class="dot-sep">·</span>{{ node.natType || '—' }}
                    <span class="dot-sep">·</span>{{ releaseVersion(node.version) }}
                  </span>
                </div>
                <div class="end">
                  <span class="tag" :class="node.pathKind === 'relay' ? 'warn' : 'ok'">{{ pathText(node.pathKind) }}</span>
                  <span class="lat num" :class="latencyClassOf(node)">{{ latencyText(node.latencyMs) }}</span>
                  <svg class="chev" viewBox="0 0 24 24" aria-hidden="true"><path :d="ARROW_ICON" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" /></svg>
                </div>
              </button>

              <!-- 行内展开：本机到该节点的这一条链路，路径在数据里已经有，直接画。 -->
              <div v-if="expanded === node.ip" class="node-detail">
                <RouteGraph :node="node" :local-name="snapshot?.hostname || '本机'" :local-ip="snapshot?.localIp || ''" />
              </div>
            </div>

            <div v-if="!remote.length" class="list-empty">暂无节点数据。</div>
          </div>
      </div>

      <aside class="rail scroll">
        <div class="rail-title">本机身份</div>

        <section class="section">
          <header>网络</header>
          <dl class="kv">
            <div><dt>内网 IP</dt><dd :title="snapshot?.localIp || ''">{{ snapshot?.localIp || '—' }}</dd></div>
            <div><dt>公网 IP</dt><dd :title="publicHint">{{ publicIpText }}</dd></div>
            <div><dt>NAT 类型</dt><dd :title="natHint">{{ snapshot?.natTypeUdp || '—' }}</dd></div>
          </dl>
        </section>

        <section class="section">
          <header>身份</header>
          <dl class="kv">
            <div><dt>设备名</dt><dd :title="snapshot?.hostname || ''">{{ snapshot?.hostname || '—' }}</dd></div>
            <div><dt>认证方式</dt><dd :title="authHint">{{ authText }}</dd></div>
            <div v-if="credential">
              <dt>凭证过期</dt>
              <dd
                :class="{ warn: credential.warn, clickable: credential.full }"
                :title="credential.full ? credential.full + '\n' + credential.hint + (credential.fine > 0 ? '\n点击切换相对 / 完整时间' : '') : credential.hint"
                @click="credentialExact = !credentialExact"
              >{{ credentialText }}</dd>
            </div>
          </dl>
        </section>

        <section class="section">
          <header>运行</header>
          <dl class="kv">
            <div v-for="item in runtimeRows" :key="item.key">
              <dt>{{ item.label }}</dt>
              <dd :title="item.title || ''">{{ item.value }}</dd>
            </div>
            <div v-if="encryption"><dt>加密算法</dt><dd>{{ encryption }}</dd></div>
            <div v-if="snapshot?.lastError" class="err">
              <dt>最后错误</dt>
              <dd :title="snapshot.lastError">{{ snapshot.lastError }}</dd>
            </div>
          </dl>
        </section>

      </aside>
    </div>
  </div>
</template>
<style scoped>
.view{flex:1 1 auto;min-height:0;display:flex;flex-direction:column;overflow:hidden}
.strip{border-radius:0;border-left:0;border-right:0;border-top:0}
.grow{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}

/* 主区与右栏各自滚动：外层不跟着内容变高，滚动条只出现在各自那一栏里。 */
.dash{flex:1 1 auto;min-height:0;display:grid;grid-template-columns:minmax(0,1fr) var(--rail);overflow:hidden}
.scroll{min-height:0;overflow-y:auto;scrollbar-gutter:stable}
/* 主区自己固定：页头、状态行、指标行、列表标题都不滚，只有节点列表滚。 */
.column{display:flex;flex-direction:column;gap:var(--s4);min-height:0;padding:var(--s5) var(--s5) var(--s5)}
.column>*{flex:none}
/*
  节点列表：内容少时按内容长（不撑满），内容多时封顶在主区剩余高度——
  上限用 flex 的剩余空间表达，不是写死像素。
*/
.column>.nodes{flex:0 1 auto;min-height:0;max-height:100%}
/* 拓扑图吃掉主区剩余高度：它本来就是"越大越好"的一块，与列表不同。 */
.column>.topo-wrap{flex:1 1 auto;min-height:0}
.rail{display:flex;flex-direction:column;gap:var(--s3);padding:var(--s5) var(--s4) var(--s6);background:var(--card);border-left:1px solid var(--line)}
.rail-title{margin-bottom:var(--s1);color:var(--ink-2);font-size:var(--fs-sm);font-weight:600}
.rail .section{margin-top:0}
/* 右栏自己滚，卡片不许被压缩：flex 子项默认会缩，窗口一矮就只剩标题。 */
.rail>.section{flex:none}

/* 两个平面紧跟页头：它们是本页第二个要回答的问题，比指标更靠上。 */
.planes{display:flex;align-items:center;gap:var(--s4);margin-top:calc(-1 * var(--s2));color:var(--muted);font-size:var(--fs-sm)}
.plane{display:inline-flex;align-items:center;gap:6px;white-space:nowrap}

.list-head{display:flex;align-items:center;gap:var(--s2);margin-top:var(--s1)}
.list-title{margin:0;color:var(--ink-2);font-size:var(--fs-sm);font-weight:600}
.list-count{color:var(--faint);font-size:var(--fs-xs)}
/* 列表标题行右端的两个下拉：字段与方向各一个，宽度按内容自适应。 */
.head-sep{flex:none;width:1px;height:16px;margin:0 var(--s2);background:var(--line)}
.select{flex:none;height:26px;padding:0 6px;min-width:74px;border:1px solid var(--line);border-radius:var(--r1);background:var(--card);color:var(--ink-2);font:inherit;font-size:var(--fs-xs);cursor:pointer}
.select:hover{border-color:var(--faint)}
.select:focus{outline:none;border-color:var(--accent)}

/* 升降序是一个切换按钮：图标与文案同时表明当前方向，点一下翻过去。 */
.sort-dir{display:inline-flex;align-items:center;gap:4px;flex:none;height:26px;padding:0 8px;border:1px solid var(--line);border-radius:var(--r1);background:var(--card);color:var(--ink-2);font-size:var(--fs-xs);cursor:pointer}
.sort-dir:hover{border-color:var(--faint)}
.dir-icon{width:13px;height:13px;color:var(--muted)}

/* 节点行：主名的副行是「地址 · 协议 · NAT · 版本」，地址本身可点复制。 */
/* 节点行的高度由内容决定：这里显式给行高上限，避免任何父级的伸缩把它拉长。 */
/* 列表按内容长，超过上限才出滚动条；横向仍然撑满主区宽度。 */
.nodes{display:block;width:100%;overflow-y:auto;scrollbar-gutter:stable}

/* 整行是一个按钮：点哪儿都展开，行内地址那一段单独拦下点击去复制。 */
.nodes .row{padding:9px 12px;flex:none;width:100%;border:0;background:none;text-align:left;font:inherit;cursor:pointer;transition:background var(--t)}
.nodes .row:hover{background:var(--disc)}
.nodes .row:focus-visible{outline:2px solid var(--accent);outline-offset:-2px}
/* 本机行的浅底由 .row.quiet 给，但上面那条 background:none 会盖掉它，这里补回来。 */
.nodes .row.quiet{background:var(--wash)}
/* 本机行与第一个节点之间也要有线：节点之间的线由 .node-item+.node-item 画，
   而第一个节点前面是本机行，不属于这条规则。 */
.nodes > .row + .node-item{border-top:1px solid var(--hair)}
.node-item+.node-item{border-top:1px solid var(--hair)}
.node-item .row{border-top:0}
.node-item.open .row{background:var(--disc)}
.node-item .chev{transition:transform var(--t)}
.node-item.open .chev{transform:rotate(90deg)}

/* 展开面板：与主区同一个底色，靠左侧一条竖轨和行连起来。 */
.node-detail{border-top:1px solid var(--hair);background:var(--wash);box-shadow:inset 3px 0 0 var(--accent-edge)}
.ip{margin:0 -3px;padding:0 3px;border-radius:4px;cursor:pointer;transition:background var(--t),color var(--t);outline:none}
.ip:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
.ip:hover{background:var(--disc);color:var(--ink)}
.ip.copied{color:var(--ok)}
.chev{flex:none;width:16px;height:16px;color:var(--faint)}
.row:hover .chev{color:var(--muted)}

.list-empty{padding:14px 12px;color:var(--faint);font-size:var(--fs-sm)}
.column>.empty{flex:1 1 auto;min-height:0}

/* 拓扑图吃掉主区剩余的高度：主区已经是定高容器，按视口百分比算会把 footer 挤出可见区。 */
.topo-wrap{display:flex;flex:1 1 auto;min-height:320px;border:1px solid var(--line);border-radius:var(--r3);overflow:hidden}


/* 右栏贴在下方的错误：整段可读，不截断。 */
.kv .err dd{color:var(--danger);white-space:normal;text-align:left}

/* 窄一档：还够并排放，只把右栏收窄——堆叠会让主区矮到只剩两行节点。 */
@media (max-width:1100px){
  .dash{grid-template-columns:minmax(0,1fr) var(--rail-tight)}
  .column{padding:var(--s4)}
  .rail{padding:var(--s4) var(--s3) var(--s5)}
}

/* 再窄才折到主区下方，两栏仍是各自独立的滚动区——面板本身不滚。
   890 是并排还能排下四格指标与五行节点的下限。 */
@media (max-width:890px){
  .dash{grid-template-columns:minmax(0,1fr);grid-template-rows:minmax(0,3fr) minmax(0,2fr);gap:0}
  .column{padding:var(--s4) var(--s4) var(--s4)}
  .rail{padding:var(--s4) var(--s4) var(--s6);border-left:0;border-top:1px solid var(--line)}
}
</style>
