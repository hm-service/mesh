<script setup lang="ts">
import { computed } from "vue";
import type { DeviceSummary } from "../api";
import { nowSec } from "../clock";
import { t } from "../i18n";
import {
  configStateClass,
  configStateText,
  connectionDotClass,
  connectionHint,
  connectionState,
  connectionText,
  meshAddress,
  relTime,
} from "../format";

const props = defineProps<{ device: DeviceSummary; expanded?: boolean }>();
const emit = defineEmits<{ open: [id: string] }>();

// 从未心跳的设备没有主机名，副标题只能说明「从未连接」，不能显示 1970 年的时间。
const seen = computed(() =>
  props.device.lastSeenAt
    ? relTime(props.device.lastSeenAt, nowSec.value)
    : t("format.never_connected"),
);
const machine = computed(
  () => props.device.hostname || (props.device.lastSeenAt ? "—" : t("format.never_connected")),
);
// 一个灯说明合成结果：绿=控制面与节点都通，红=只通一半，灰=都不通。
const link = computed(() => connectionState(props.device));
const linkHint = computed(() => connectionHint(props.device, seen.value));
// 上行是设备当前跑的版本，下行点明能升到哪一版；没有可更新版本时整块只剩一行。
const currentVersion = computed(() => {
  if (props.device.lastAppVersion) return props.device.lastAppVersion;
  if (props.device.appVersion) return t("format.not_reported");
  if (props.device.lastPlatform) return t("format.not_released");
  return "—";
});
const updateTo = computed(() => {
  if (!props.device.appVersion || props.device.appState === "current") return "";
  return props.device.appVersion;
});
</script>

<template>
  <div
    class="dev-row"
    :class="{
      open: expanded,
      'is-offline': device.status === 'offline',
    }"
    role="button"
    tabindex="0"
    :aria-expanded="expanded ? 'true' : 'false'"
    :aria-label="t('device.row.open_hint', { name: device.name })"
    :data-device-id="device.id"
    @click="emit('open', device.id)"
    @keydown.enter.prevent="emit('open', device.id)"
    @keydown.space.prevent="emit('open', device.id)"
  >
    <span
      class="drag-handle"
      data-device-handle
      :title="t('device.row.drag_hint')"
      aria-hidden="true"
      @click.stop
    >
      <svg viewBox="0 0 8 14" fill="currentColor" aria-hidden="true">
        <circle cx="2" cy="2" r="1.3" />
        <circle cx="6" cy="2" r="1.3" />
        <circle cx="2" cy="7" r="1.3" />
        <circle cx="6" cy="7" r="1.3" />
        <circle cx="2" cy="12" r="1.3" />
        <circle cx="6" cy="12" r="1.3" />
      </svg>
    </span>

    <div class="cell name">
      <div class="name-line">
        <span class="nm" :title="device.name">{{ device.name }}</span>
        <span v-if="device.identity === 'formal'" class="tag accent">{{
          t("device.row.formal")
        }}</span>
        <span v-else-if="device.identity === ''" class="tag danger">{{
          t("device.row.config_error")
        }}</span>
      </div>
      <span class="sub" :title="machine">{{ machine }}</span>
    </div>

    <div class="cell addr" :data-label="t('device.row.label_address')">
      <span class="mono">{{ meshAddress(device) }}</span>
    </div>

    <div class="cell live" :data-label="t('device.row.label_state')" :title="linkHint">
      <span :class="connectionDotClass(link)" />
      <span>{{ connectionText(link) }}</span>
    </div>

    <div class="cell" :data-label="t('device.row.label_config')">
      <span :class="configStateClass(device.configState)">{{
        configStateText(device.configState)
      }}</span>
    </div>

    <div class="cell app" :data-label="t('device.row.label_version')">
      <div class="version-line">
        <span class="version" :class="{ 'is-empty': !device.lastAppVersion }">{{
          currentVersion
        }}</span>
        <span v-if="updateTo" class="tag warn">{{ t("format.app_stale") }}</span>
      </div>
      <span v-if="updateTo" class="update-to">{{
        t("device.row.update_to", { version: updateTo })
      }}</span>
    </div>

    <div class="cell seen" :data-label="t('device.row.label_seen')">{{ seen }}</div>

    <div class="cell go" :class="{ open: expanded }" aria-hidden="true">
      <span class="go-btn">
        <svg
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M6 3.5 10.5 8 6 12.5" />
        </svg>
      </span>
    </div>
  </div>
</template>
