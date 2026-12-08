<script setup lang="ts">
import { computed, ref } from "vue";
import { useClient } from "../client";
import PageHead from "../components/PageHead.vue";
import { clockTime, dateTime, lastErrorOf, publicIpHint, publicIpText } from "../format";

// 只读板块：身份、网络位置、内核与配置的只读快照。原先是网络页右栏的「网络 / 身份 /
// 运行」三节，现在拆成四张常驻卡（网络、身份、内核、配置与客户端）加一张按需出现的
// 「最近错误」。本页不写配置、不触发动作，所有数字都来自每秒一次的轮询快照。
const { snapshot } = useClient();

// ---- 网络 ----
const networkName = computed(() => snapshot.value?.networkName || "—");
const localIp = computed(() => snapshot.value?.localIp || "—");

// 公网 IP 与 NAT 来自 core 的 STUN 探测，措辞与侧栏同源（format.ts）。
const publicIp = computed(() => publicIpText(snapshot.value));
const publicHint = computed(() => publicIpHint(snapshot.value));
const natType = computed(() => snapshot.value?.natTypeUdp || "—");
const natHint = computed(() => {
  const udp = snapshot.value?.natTypeUdp || "未知";
  const tcp = snapshot.value?.natTypeTcp || "未知";
  return (
    "STUN 判定的 NAT 类型（UDP / TCP 分别为 " +
    udp +
    " / " +
    tcp +
    "）；Unknown 表示探测未完成或 STUN 服务器不足两个"
  );
});

// ---- 身份 ----
const hostname = computed(() => snapshot.value?.hostname || "—");

const AUTH_TEXT: Record<string, string> = { formal: "节点私钥", credential: "凭据" };
const authMode = computed(() => snapshot.value?.authMode ?? "");
const authText = computed(() => AUTH_TEXT[authMode.value] ?? "—");
const authHint = computed(() => {
  if (authMode.value === "formal")
    return "正式节点：配置里有 network_secret，身份是 secure_mode 的节点私钥";
  if (authMode.value === "credential")
    return "凭据节点：身份是控制面签发的凭据（config/credential.json）";
  return "还没有身份：未注册，或配置与凭据都还没下发";
});

// 正式节点没有凭据，这一行整行不显示；凭据节点还没记下过期时刻时如实写「未知」。
// 平时显示粗粒度时间，完整时刻挂在 tooltip 上，点一下也能切过去。
const credential = computed(() => {
  if (authMode.value !== "credential") return null;
  const at = snapshot.value?.credentialExpiry ?? 0;
  if (!at) {
    return {
      text: "未知",
      full: "",
      warn: false,
      hint: "旧版本的凭据文件里没有记这一项，控制面下次签发时补上",
      fine: 0,
    };
  }
  const now = Date.now() / 1000;
  const left = at - now;
  if (left <= 0) {
    return {
      text: "已过期",
      full: dateTime(at),
      warn: true,
      hint: "凭据已过期，控制面下次签发时会换新",
      fine: 0,
    };
  }
  // 越近越细：超过两天按天、超过两小时按小时，其余按分钟——分钟是能显示的最小粒度。
  const days = Math.floor(left / 86400);
  const hours = Math.floor(left / 3600);
  const minutes = Math.max(1, Math.floor(left / 60));
  const text = days >= 2 ? days + " 天后" : hours >= 2 ? hours + " 小时后" : minutes + " 分钟后";
  return {
    text,
    full: dateTime(at),
    warn: false,
    hint: "控制面给出的凭据过期时刻",
    fine: days >= 2 ? 0 : hours >= 2 ? 1 : 2,
  };
});

const credentialExact = ref(false);
const credentialText = computed(() => {
  const item = credential.value;
  if (!item) return "";
  return credentialExact.value && item.full ? item.full : item.text;
});

// ---- 内核 ----
// core 本代的运行时长：轮询每次都会换掉 snapshot 引用，所以它会跟着走。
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

const coreRows = computed(() => [
  {
    key: "core-version",
    label: "core 版本",
    value: snapshot.value?.coreVersion || "—",
    title: snapshot.value?.coreVersion || "",
  },
  {
    key: "core-proc",
    label: "core 进程",
    value: snapshot.value?.coreRunning ? "运行中" : "未运行",
    title: "",
  },
  { key: "uptime", label: "已运行", value: uptime.value, title: "" },
  {
    key: "heartbeat",
    label: "最近心跳",
    value: clockTime(snapshot.value?.lastHeartbeat ?? 0),
    title: "",
  },
  { key: "cipher", label: "加密算法", value: snapshot.value?.encryption || "—", title: "" },
]);

// ---- 配置 ----
const serverHost = computed(() => (snapshot.value?.serverUrl ?? "").replace(/^https?:\/\//, ""));
const configUpdatedAt = computed(() => snapshot.value?.configUpdatedAt ?? 0);
const configRows = computed(() => [
  {
    key: "server",
    label: "服务端",
    value: serverHost.value || "—",
    title: snapshot.value?.serverUrl || "",
  },
  {
    key: "hash",
    label: "配置 hash",
    value: snapshot.value?.configHash ? snapshot.value.configHash.slice(0, 12) : "—",
    title: snapshot.value?.configHash || "",
  },
  {
    key: "config-at",
    label: "配置更新",
    value: dateTime(configUpdatedAt.value),
    title: "config/config.toml 的最后修改时间",
  },
]);

// ---- 客户端 ----
// 面板地址就是当前页面，浏览器已经给了。
const panelHost = window.location.host;
const clientRows = computed(() => [
  { key: "app", label: "版本", value: snapshot.value?.appVersion || "—", title: "" },
  { key: "panel", label: "面板地址", value: panelHost, title: panelHost },
]);

const lastError = computed(() => lastErrorOf(snapshot.value));
</script>
<template>
  <div class="view">
    <div class="page">
      <PageHead title="运行信息" sub="本机的身份与运行状态，只读。" />

      <!-- 由近及远：先本机在网络里的位置，再身份，最后内核、配置与客户端。 -->
      <section class="section">
        <header>网络</header>
        <div class="body">
          <dl class="kv">
            <div>
              <dt>网络名</dt>
              <dd :title="networkName">{{ networkName }}</dd>
            </div>
            <div>
              <dt>内网 IP</dt>
              <dd :title="localIp">{{ localIp }}</dd>
            </div>
            <div>
              <dt>公网 IP</dt>
              <dd :title="publicHint">{{ publicIp }}</dd>
            </div>
            <div>
              <dt>NAT 类型</dt>
              <dd :title="natHint">{{ natType }}</dd>
            </div>
          </dl>
        </div>
      </section>

      <section class="section">
        <header>身份</header>
        <div class="body">
          <dl class="kv">
            <div>
              <dt>设备名</dt>
              <dd :title="hostname">{{ hostname }}</dd>
            </div>
            <div>
              <dt>认证方式</dt>
              <dd :title="authHint">{{ authText }}</dd>
            </div>
            <div v-if="credential">
              <dt>凭证过期</dt>
              <dd
                :class="{ warn: credential.warn, clickable: credential.full }"
                :title="
                  credential.full
                    ? credential.full +
                      '\n' +
                      credential.hint +
                      (credential.fine > 0 ? '\n点击切换相对 / 完整时间' : '')
                    : credential.hint
                "
                @click="credentialExact = !credentialExact"
              >
                {{ credentialText }}
              </dd>
            </div>
          </dl>
        </div>
      </section>

      <section class="section">
        <header>内核</header>
        <div class="body">
          <dl class="kv">
            <div v-for="item in coreRows" :key="item.key">
              <dt>{{ item.label }}</dt>
              <dd :title="item.title">{{ item.value }}</dd>
            </div>
          </dl>
        </div>
      </section>

      <section class="section">
        <header>配置与客户端</header>
        <div class="body">
          <dl class="kv">
            <div v-for="item in configRows" :key="item.key">
              <dt>{{ item.label }}</dt>
              <dd :title="item.title">{{ item.value }}</dd>
            </div>
            <div v-for="item in clientRows" :key="item.key">
              <dt>{{ item.label }}</dt>
              <dd :title="item.title">{{ item.value }}</dd>
            </div>
          </dl>
        </div>
      </section>

      <!-- 最近错误只在有时出现：它不属于任何一栏的常态，单独一张卡反而更醒目。 -->
      <section v-if="lastError" class="section fault">
        <header>最近错误</header>
        <div class="body">
          <p class="err-text" :title="lastError">{{ lastError }}</p>
        </div>
      </section>
    </div>
  </div>
</template>
<style scoped>
.view {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
}
.page {
  max-width: 960px;
  margin: 0 auto;
  padding: var(--s5) var(--s5) var(--s6);
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--s3);
  align-items: start;
}
/* 页头横跨两列；卡片按 DOM 顺序两两成行。 */
.page > :first-child {
  grid-column: 1/-1;
}
.page .section {
  margin-top: 0;
}
.body {
  padding: var(--s3);
}

/* 最近错误整段可读，不截断：这是用户唯一能看到原文的地方；它跨两列，出现时最醒目。 */
.section.fault {
  grid-column: 1/-1;
  border-color: rgba(180, 35, 24, 0.28);
}
.section.fault > header {
  color: var(--danger);
}
.err-text {
  margin: 0;
  font-family: var(--mono);
  font-size: var(--fs-xs);
  line-height: 1.6;
  color: var(--danger);
  white-space: pre-wrap;
  word-break: break-word;
  user-select: all;
}

/* 主区不够宽时回到单列：一列 720，和设置页同一档宽度。 */
@media (max-width: 1100px) {
  .page {
    max-width: 720px;
    grid-template-columns: 1fr;
  }
}
</style>
