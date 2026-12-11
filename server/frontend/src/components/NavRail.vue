<script setup lang="ts">
import { computed } from "vue";
import BrandMark from "./BrandMark.vue";
import NavIcon from "./NavIcon.vue";
import type { DeviceSummary } from "../api";
import type { Page } from "../router";
import { t } from "../i18n";

// 左侧导航：品牌、三块页面、退出动作。侧栏只回答「旁边有哪些页」——设备数、在线数、
// 网段这些控制面事实在主区里（设备页的指标行与列表），不在这里再抄一份。
const props = defineProps<{
  page: Page;
  devices: DeviceSummary[];
  /** refreshedAt 是最近一次取到设备列表的时刻，空串表示还没取到。 */
  refreshedAt: string;
}>();

const emit = defineEmits<{ navigate: [page: Page]; logout: [] }>();

const total = computed(() => props.devices.length);

interface NavItem {
  id: Page;
  label: string;
  count?: string;
}

const items = computed<NavItem[]>(() => [
  { id: "device", label: t("nav.device"), count: String(total.value) },
  { id: "log", label: t("nav.log") },
  { id: "config", label: t("nav.config") },
]);
</script>

<template>
  <aside class="rail">
    <div class="rail-brand">
      <BrandMark :size="24" />
      <span class="name">Mesh</span>
      <small>{{ t("app.console") }}</small>
    </div>

    <nav class="rail-list" :aria-label="t('nav.label')">
      <button
        v-for="item in items"
        :key="item.id"
        type="button"
        class="item"
        :class="{ on: page === item.id }"
        :aria-current="page === item.id ? 'page' : undefined"
        @click="emit('navigate', item.id)"
      >
        <span class="ic"><NavIcon :id="item.id" /></span>
        <span class="tx"
          ><b>{{ item.label }}</b></span
        >
        <span v-if="item.count" class="cnt">{{ item.count }}</span>
      </button>
    </nav>

    <div class="foot">
      <button class="btn" type="button" @click="emit('logout')">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M13.4 4.8H6.6A1.8 1.8 0 0 0 4.8 6.6v10.8a1.8 1.8 0 0 0 1.8 1.8h6.8" />
          <path d="M17.2 8.8 20.4 12l-3.2 3.2M20.4 12H10.6" />
        </svg>
        <span class="lbl">{{ t("nav.logout") }}</span>
      </button>
      <div class="meta">
        {{ refreshedAt ? t("nav.refreshed_at", { time: refreshedAt }) : t("nav.not_loaded") }}
      </div>
    </div>
  </aside>
</template>

<style scoped>
/* 骨架与客户端侧栏同一套：品牌行、导航、底部动作，尺寸全走令牌。 */
.rail {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--card);
  border-right: 1px solid var(--line);
}
.rail-brand {
  flex: none;
  height: var(--appbar-desktop);
  display: flex;
  align-items: center;
  gap: var(--s2);
  padding: 0 var(--s4);
}
.rail-brand .name {
  font-size: var(--fs-md);
  font-weight: 600;
  letter-spacing: 0.01em;
}
.rail-brand small {
  color: var(--muted);
  font-size: var(--fs-sm);
}

/* 导航：一行一块，图标在浅底方块里；选中只换底色与图标色，形状不变。 */
.rail-list {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: var(--s2) var(--s3) 0;
}
/* 服务端有全局 button 基线（30px 高、12px 字、line-height:normal），导航项是 <button> 而不是
   客户端的 <a>，这三项必须显式写回来：不写 height:auto 会被压成 30px（32px 图标溢出行外），
   不写字号与行高则与客户端差 1px 字号和 4px 行高。 */
.item {
  display: flex;
  align-items: center;
  gap: var(--s3);
  width: 100%;
  height: auto;
  padding: var(--s2) 10px;
  border: 0;
  border-radius: var(--r2);
  background: none;
  color: var(--ink-2);
  font-family: inherit;
  font-size: var(--fs);
  line-height: 1.55;
  text-align: left;
  cursor: pointer;
  transition: background var(--t);
}
.item:hover {
  background: var(--disc);
}
.item.on {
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
.item.on .ic {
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
.item.on .cnt {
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
.foot svg {
  flex: none;
  width: 14px;
  height: 14px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.7;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.meta {
  color: var(--faint);
  font-size: var(--fs-xs);
  text-align: center;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* 窄屏降级：侧栏收成图标条。文字标签让位，动作留图标，形状不变。 */
@media (max-width: 880px) {
  .rail-brand {
    justify-content: center;
    padding: 0;
  }
  .rail-brand .name,
  .rail-brand small {
    display: none;
  }
  .rail-list {
    padding: var(--s2) var(--s2) 0;
  }
  .item {
    justify-content: center;
    padding: var(--s2) 0;
    gap: 0;
  }
  .tx,
  .cnt {
    display: none;
  }
  .foot {
    padding: var(--s3) var(--s2);
  }
  .lbl,
  .meta {
    display: none;
  }
}
</style>
