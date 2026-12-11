<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useClient } from "../client";
import { useManualRefresh } from "../refresh";

const { logs } = useClient();
const box = ref<HTMLElement | null>(null);
// 手动刷新：后端读的是进程内存里的队列，拉一次很便宜；不必等下一个 5 秒窗口。
const { busy: refreshing, run: reload } = useManualRefresh();

type Filter = "all" | "app" | "core";

const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "全部" },
  { id: "app", label: "应用" },
  { id: "core", label: "core" },
];

const filter = ref<Filter>("all");
const query = ref("");
const following = ref(true);
const clock = ref("");

// 后端只会写 app 与 core；其它来源名一律按 core 归类。
function sourceOf(source: string): string {
  return source === "app" ? "app" : "core";
}

interface Row {
  time: string;
  source: string;
  text: string;
  /** 后端把相邻的重复行合并过，这里是合并掉的条数（1 表示没合并）。 */
  count: number;
}

// core 的多行输出（anyhow 的 Caused by 分支、listeners 数组）每一行都是独立记录，
// 逐行渲染会变成一列重复时间戳 + 孤零零的 ")"。以缩进开头、或只有一个收尾括号的行，
// 并回同一个块，按原文换行显示。只并同一来源的上一行：core 的多行块紧跟一条 app 行时，
// 不分来源会把续行挂到 app 行下面。
const merged = computed<Row[]>(() => {
  const out: Row[] = [];
  for (const line of logs.value) {
    const source = sourceOf(line.source);
    const last = out[out.length - 1];
    if (
      last &&
      last.source === source &&
      (line.text.startsWith(" ") || /^[)\]}]$/.test(line.text))
    ) {
      last.text += "\n" + line.text;
      continue;
    }
    out.push({ time: line.time, source, text: line.text, count: line.count ?? 1 });
  }
  return out;
});

const counts = computed<Record<Filter, number>>(() => ({
  all: merged.value.length,
  app: merged.value.filter((row) => row.source === "app").length,
  core: merged.value.filter((row) => row.source === "core").length,
}));

const shown = computed(() => {
  const needle = query.value.trim().toLowerCase();
  return merged.value.filter((row) => {
    if (filter.value !== "all" && row.source !== filter.value) return false;
    if (needle && !row.text.toLowerCase().includes(needle)) return false;
    return true;
  });
});

// 级别给整行一条浅色底纹与左边缘竖线，ERROR 再把正文染红：正文本来就密，
// 只有最需要一眼找到的那一档着色。类名带 lv- 前缀，避免和通用的 .err 提示框撞在一起。
function level(text: string): string {
  if (/ERROR|FATAL/.test(text)) return "lv-error";
  if (/WARN/.test(text)) return "lv-warn";
  return "";
}

// 滚动条在底部就视为「跟随」，往上翻就停住——不做显式开关。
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

// 跟随与否要在更新前量（那时 scrollTop 还对着旧内容），滚动放到更新后做
// （那时 scrollHeight 才是新内容的高度）。用两个 watcher 把这两件事分开。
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

let timer = 0;

// 切到日志页时这里已经攒着上一轮的旧内容，不主动贴底就会停在顶部。
onMounted(() => {
  scrollToBottom();
  const tick = (): void => {
    clock.value = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  };
  tick();
  timer = window.setInterval(tick, 1000);
});

onUnmounted(() => window.clearInterval(timer));
</script>

<template>
  <div class="view">
    <div class="bar">
      <div class="segmented">
        <button
          v-for="item in FILTERS"
          :key="item.id"
          type="button"
          :class="{ on: filter === item.id }"
          @click="filter = item.id"
        >
          {{ item.label }}<span class="n">{{ counts[item.id] }}</span>
        </button>
      </div>
      <input
        v-model="query"
        class="q"
        type="search"
        placeholder="过滤日志内容"
        autocomplete="off"
        spellcheck="false"
      />
      <span class="grow" />
      <button class="btn" type="button" :disabled="refreshing" @click="reload">刷新</button>
      <button class="btn follow" type="button" :class="{ on: following }" @click="pinBottom">
        <i class="lamp" :class="following ? 'full' : 'none'" />{{
          following ? "跟随中" : "回到最新"
        }}
      </button>
    </div>

    <div ref="box" class="logbox" @scroll="onScroll">
      <div
        v-for="(row, index) in shown"
        :key="index"
        class="lrow"
        :class="[row.source, level(row.text)]"
      >
        <span class="lts">{{ row.time }}</span>
        <span class="lsrc">[{{ row.source }}]</span>
        <span class="ltx"
          >{{ row.text }}<span v-if="row.count > 1" class="lrep">×{{ row.count }}</span></span
        >
      </div>
      <div v-if="!shown.length" class="empty">
        <strong>{{ logs.length ? "没有匹配的日志" : "暂无日志" }}</strong>
        <span v-if="logs.length">换个关键词，或把来源切回「全部」。</span>
      </div>
    </div>

    <footer class="foot">
      <span class="tnum">共 {{ shown.length }} 行</span>
      <template v-if="query.trim()">
        <span class="dim">·</span>
        <span class="tnum">筛自 {{ logs.length }}</span>
      </template>
      <span class="dim">·</span>
      <span>[app] 客户端事件 · [core] easytier-core 输出</span>
      <span class="dim">·</span>
      <span>最近 200 行 · 每 5 秒自动刷新</span>
      <span class="grow" />
      <span class="dim tnum">{{ clock }}</span>
    </footer>
  </div>
</template>

<style scoped>
.view {
  flex: 1 1 auto;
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

/* 工具条只放三件事：来源分段、内容过滤、是否跟随。 */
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
.lsrc {
  font-size: var(--fs-xs);
  color: var(--accent);
}
.lrow.core .lsrc {
  color: var(--faint);
}
.ltx {
  white-space: pre-wrap;
  word-break: break-all;
}
/* 后端把相邻的相同行合并过并给出条数；不显示这个数，重复日志看起来就像丢了。 */
.lrep {
  margin-left: var(--s2);
  color: var(--faint);
  font-size: var(--fs-xs);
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
</style>
