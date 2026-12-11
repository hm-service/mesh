<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { api, ApiError } from "../api";
import { filterLogs, parseLogLine, type LogEntry, type LogLevelFilter } from "../logformat";
import { Sequence } from "../sequence";
import { locale, t } from "../i18n";

const emit = defineEmits<{
  unauthorized: [];
  toast: [title: string, message: string, kind: "ok" | "err"];
}>();

const POLL_MS = 5000;
// 一次取 200 行：与面板可见的行数一致，后端缓存是 1024 行。
const LIMIT = 200;

const LEVELS: { id: LogLevelFilter; labelKey: string }[] = [
  { id: "all", labelKey: "log.level_all" },
  { id: "warn", labelKey: "log.level_warn" },
  { id: "error", labelKey: "log.level_error" },
];

const entries = ref<LogEntry[]>([]);
const level = ref<LogLevelFilter>("all");
const query = ref("");
const following = ref(true);
const busy = ref(false);
const errorText = ref("");
const clock = ref("");
const box = ref<HTMLElement | null>(null);

let timer: number | undefined;
let clockTimer: number | undefined;
// 请求代次：轮询与手动刷新会重叠，只有最后发出的那一次响应可以落地。手动刷新照样
// 立刻发请求，只是更早发出的慢响应回来时不再覆盖它。
const requests = new Sequence();

async function load(manual = false): Promise<void> {
  if (manual) busy.value = true;
  const request = requests.next();
  try {
    const payload = await api.listLogs(LIMIT);
    if (requests.stale(request)) return;
    entries.value = payload.lines.map(parseLogLine);
    errorText.value = "";
  } catch (err) {
    // 被更新请求取代的旧响应（含错误）一律丢弃，免得慢响应把新快照盖回去。
    if (requests.stale(request)) return;
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    errorText.value = err instanceof Error ? err.message : t("log.load_failed");
    if (manual) emit("toast", t("common.refresh_failed"), errorText.value, "err");
  } finally {
    if (manual) busy.value = false;
  }
}

function refresh(): void {
  void load(true);
}

function startPolling(): void {
  stopPolling();
  timer = window.setInterval(() => void load(), POLL_MS);
}

function stopPolling(): void {
  if (timer !== undefined) {
    window.clearInterval(timer);
    timer = undefined;
  }
}

const shown = computed(() => filterLogs(entries.value, level.value, query.value));

// 分段按钮上的数字：每档各有多少行，与 client 日志页的计数一致。
const counts = computed<Record<LogLevelFilter, number>>(() => ({
  all: entries.value.length,
  warn: filterLogs(entries.value, "warn", "").length,
  error: filterLogs(entries.value, "error", "").length,
}));

// 跟随：滚动条在底部就继续贴底，用户往上翻就停住。与 client 日志页同一套规则：
// 更新前量一次是否在底部，更新后只在当时位于底部时才滚到新内容。
const BOTTOM_SLACK = 12;

function atBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_SLACK;
}

function scrollToBottom(): void {
  const el = box.value;
  if (el) el.scrollTop = el.scrollHeight;
}

function onScroll(): void {
  const el = box.value;
  if (el) following.value = atBottom(el);
}

function pinBottom(): void {
  following.value = true;
  scrollToBottom();
}

watch(
  shown,
  () => {
    const el = box.value;
    if (el) following.value = atBottom(el);
  },
  { flush: "pre" },
);

watch(
  shown,
  () => {
    if (following.value) scrollToBottom();
  },
  { flush: "post" },
);

// 类名带 lv- 前缀：控制台里另有 .err 提示框，直接用 err 会把圆角与描边带进日志行。
function levelClass(entry: LogEntry): string {
  if (entry.level === "ERROR") return "lv-error";
  if (entry.level === "WARN") return "lv-warn";
  return "";
}

function tickClock(): void {
  clock.value = new Date().toLocaleTimeString(locale(), { hour12: false });
}

onMounted(() => {
  void load();
  startPolling();
  scrollToBottom();
  tickClock();
  clockTimer = window.setInterval(tickClock, 1000);
});

onBeforeUnmount(() => {
  stopPolling();
  if (clockTimer !== undefined) window.clearInterval(clockTimer);
});
</script>

<template>
  <div class="view">
    <div class="bar">
      <div class="segmented">
        <button
          v-for="item in LEVELS"
          :key="item.id"
          type="button"
          :class="{ on: level === item.id }"
          @click="level = item.id"
        >
          {{ t(item.labelKey) }}<span class="n">{{ counts[item.id] }}</span>
        </button>
      </div>
      <input
        v-model="query"
        class="q"
        type="search"
        :placeholder="t('log.filter_placeholder')"
        autocomplete="off"
        spellcheck="false"
      />
      <span v-if="errorText" class="err-text">{{ errorText }}</span>
      <span class="grow" />
      <button class="btn" type="button" :disabled="busy" @click="refresh">
        {{ t("common.refresh") }}
      </button>
      <button class="btn follow" type="button" :class="{ on: following }" @click="pinBottom">
        <i class="lamp" :class="following ? 'full' : 'none'" />{{
          following ? t("log.following") : t("log.pin")
        }}
      </button>
    </div>

    <div ref="box" class="logbox" @scroll="onScroll">
      <div v-for="(entry, index) in shown" :key="index" class="lrow" :class="levelClass(entry)">
        <span class="lts">{{ entry.time }}</span>
        <span class="lsrc">{{ entry.level }}</span>
        <span class="ltx">{{ entry.text }}</span>
      </div>
      <div v-if="!shown.length" class="empty">
        <strong>{{ entries.length ? t("log.empty_filtered") : t("log.empty") }}</strong>
        <span v-if="entries.length">{{ t("log.empty_filtered_hint") }}</span>
      </div>
    </div>

    <footer class="foot">
      <span class="tnum">{{ t("log.total", { count: shown.length }) }}</span>
      <template v-if="entries.length !== shown.length">
        <span class="dim">·</span>
        <span class="tnum">{{ t("log.filtered_from", { count: entries.length }) }}</span>
      </template>
      <span class="dim">·</span>
      <span>{{ t("log.footer_hint") }}</span>
      <span class="grow" />
      <span class="dim tnum">{{ clock }}</span>
    </footer>
  </div>
</template>

<style scoped>
/* 与客户端日志页同一套布局：工具条 + 日志区 + 底栏，整页不滚。 */
.view {
  flex: 1 1 auto;
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--card);
}
.grow {
  flex: 1;
  min-width: 0;
}

/* 工具条只放四件事：级别分段、内容过滤、刷新、是否跟随。 */
.bar {
  flex: none;
  display: flex;
  align-items: center;
  gap: var(--s3);
  padding: var(--s3) var(--s4);
  border-bottom: 1px solid var(--line);
}
.q {
  max-width: 320px;
  flex: 1 1 auto;
  height: 30px;
  padding: 0 10px;
  border: 1px solid var(--line);
  border-radius: var(--r2);
  background: var(--card);
  color: var(--ink);
  font: inherit;
  font-size: var(--fs-sm);
  outline: none;
}
.q:focus {
  border-color: var(--accent);
}
.q::placeholder {
  color: var(--faint);
}
.err-text {
  color: var(--danger);
  font-size: var(--fs-sm);
}

/* 跟随按钮借用 .btn，只补一颗灯；跟随中那档用绿色描边。 */
.follow .lamp {
  width: 6px;
  height: 6px;
}
.follow.on {
  border-color: rgba(22, 128, 60, 0.35);
  color: var(--ok);
}

/* 日志是唯一用等宽字体的地方：字符网格本身就是信息。左边缘那条 2px 的线
   只在告警行出现，正常行留透明占位，免得两种行宽度不一致。 */
.logbox {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: var(--s2) 0;
  font: var(--fs-sm)/1.65 var(--mono);
  color: var(--ink-2);
  scrollbar-gutter: stable;
}
.lrow {
  display: grid;
  grid-template-columns: 58px 46px minmax(0, 1fr);
  gap: var(--s2);
  align-items: baseline;
  padding: 2px var(--s4);
  border-left: 2px solid transparent;
}
.lrow:hover {
  background: var(--wash);
}
.lrow.lv-warn {
  background: var(--warn-weak);
  border-left-color: var(--lamp-half);
}
.lrow.lv-error {
  background: var(--danger-weak);
  border-left-color: var(--danger);
}
/* ERROR 行正文也取红色：只靠两种 8% 底纹，红与橙在浅底上几乎分不出来。 */
.lrow.lv-error .ltx {
  color: var(--danger);
}
.lts {
  color: var(--faint);
}
/* 级别列与客户端日志页的来源列同一档灰：级别主要靠整行底纹与左边缘竖线，
   只有 ERROR 的正文再染红。 */
.lsrc {
  font-size: var(--fs-xs);
  color: var(--faint);
}
.ltx {
  white-space: pre-wrap;
  word-break: break-all;
}

.foot {
  flex: none;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding: 7px var(--s4);
  border-top: 1px solid var(--line);
  background: var(--wash);
  font-size: var(--fs-xs);
  color: var(--muted);
}
.foot .dim {
  color: var(--faint);
}

@media (max-width: 760px) {
  .bar {
    flex-wrap: wrap;
    gap: var(--s2);
  }
  .q {
    max-width: none;
    order: 3;
    flex-basis: 100%;
  }
  .logbox {
    font-size: var(--fs-xs);
  }
  .lrow {
    grid-template-columns: 52px 42px minmax(0, 1fr);
    padding: 2px var(--s3);
  }
}
</style>
