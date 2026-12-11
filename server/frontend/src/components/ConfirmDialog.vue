<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { useOverlayClose } from "../modal";
import { t } from "../i18n";

const props = defineProps<{
  title: string;
  confirmLabel: string;
  busy?: boolean;
  danger?: boolean;
}>();
const emit = defineEmits<{ cancel: []; confirm: [] }>();
const overlay = useOverlayClose(() => {
  if (!props.busy) emit("cancel");
});

/** Esc 只关最上面这层：捕获阶段截住，抽屉的全局 Esc 不会再跟着响应。 */
function onKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  event.stopPropagation();
  if (!props.busy) emit("cancel");
}

const cancelButton = ref<HTMLButtonElement | null>(null);

onMounted(() => {
  window.addEventListener("keydown", onKey, true);
  // 默认焦点给「取消」：确认操作可能是危险动作，不允许一个回车就执行。
  cancelButton.value?.focus();
});
onBeforeUnmount(() => window.removeEventListener("keydown", onKey, true));
</script>

<template>
  <div class="modal" @mousedown="overlay.onMousedown" @click="overlay.onClick">
    <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="confirm-dialog-title">
      <h2 id="confirm-dialog-title" class="dialog-title">{{ title }}</h2>
      <div class="dialog-body">
        <slot />
      </div>
      <div class="dialog-actions">
        <button ref="cancelButton" type="button" :disabled="busy" @click="emit('cancel')">
          {{ t("common.cancel") }}
        </button>
        <button
          :class="danger ? 'danger solid' : 'primary'"
          type="button"
          :disabled="busy"
          @click="emit('confirm')"
        >
          {{ busy ? t("common.processing") : confirmLabel }}
        </button>
      </div>
    </div>
  </div>
</template>
