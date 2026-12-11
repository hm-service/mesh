<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { api, ApiError } from "../api";
import { validateToml } from "../format";
import { useOverlayClose } from "../modal";
import { nextFreeAddress } from "../template";
import { t } from "../i18n";
import ConfigTemplateEditor from "./ConfigTemplateEditor.vue";

// devices 是控制台已经在手上的设备列表：建议地址与撞车提示都从它算，不再另开接口。
const props = defineProps<{ devices: { name: string; ipv4: string }[] }>();

const emit = defineEmits<{
  close: [];
  created: [];
  toast: [title: string, message: string, kind: "ok" | "err"];
  unauthorized: [];
}>();

const name = ref("");
// 公钥是槽位的身份：设备侧在设置页显示，用户抄过来。它不是秘密，但抄错一个字符
// 就等于建了一个永远等不到登记的槽位，所以形状在提交前先判一遍。
const pubkey = ref("");
// template 是服务端给的默认模板原文（带占位符），只交给编辑器做初值；
// 之后模板与表单值都由 ConfigTemplateEditor 管。
const template = ref("");
// suggestion 是加载时算出的建议地址，之后不再跟着轮询变。
const suggestion = ref("");
const error = ref("");
const address = ref("");
const busy = ref(false);
const locked = ref(false);
const templateReady = ref(false);
const templateError = ref("");
const editor = ref<InstanceType<typeof ConfigTemplateEditor> | null>(null);
const nameInput = ref<HTMLInputElement | null>(null);
// 请求在途时关掉对话框，创建结果与地址面板都会丢：三种关闭路径（遮罩、取消、
// Escape）在 busy 时都无效。locked 是成功后的地址面板，此时已无在途请求，可以关。
const overlay = useOverlayClose(() => {
  if (!busy.value) emit("close");
});

/** Esc 只关这一层：捕获阶段截住，全局 Escape 不会在 busy 时把对话框关掉。 */
function onKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  event.stopPropagation();
  if (!busy.value) emit("close");
}

// 默认模板只有服务端一份：取不到就不让建，否则会写出一份和全网不一致的配置。
async function loadTemplate() {
  templateError.value = "";
  try {
    const payload = await api.template();
    suggestion.value = nextFreeAddress(props.devices);
    template.value = payload.template;
    templateReady.value = true;
  } catch (err) {
    templateReady.value = false;
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    templateError.value =
      err instanceof ApiError ? err.message : t("device.new.template_load_failed");
  }
}

onMounted(() => {
  window.addEventListener("keydown", onKey, true);
  void loadTemplate();
  // 打开就把焦点放进第一个输入框，读屏与键盘用户不必从被遮住的背景开始 Tab。
  nameInput.value?.focus();
});
onBeforeUnmount(() => window.removeEventListener("keydown", onKey, true));

async function submit() {
  if (busy.value || locked.value) return;
  error.value = "";
  const trimmed = name.value.trim();
  if (!templateReady.value || !editor.value) {
    error.value = t("device.new.template_not_ready");
    return;
  }
  if (!trimmed) {
    error.value = t("config.name_required");
    return;
  }
  const built = editor.value.buildConfig();
  if ("error" in built) {
    error.value = built.error;
    return;
  }
  const warning = validateToml(built.config);
  if (warning) {
    error.value = warning;
    return;
  }
  const key = pubkey.value.trim();
  if (!isDeviceKey(key)) {
    error.value = t("device.new.key_invalid");
    return;
  }
  busy.value = true;
  try {
    const created = await api.createDevice(trimmed, built.config, key);
    address.value = created.ipv4 ?? "";
    locked.value = true;
    emit("toast", t("device.new.created_title"), trimmed, "ok");
    emit("created");
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    error.value = err instanceof Error ? err.message : t("common.create_failed");
  } finally {
    busy.value = false;
  }
}

/** 32 字节 Ed25519 公钥的标准 base64：44 个字符、带一个 '=' 填充。 */
function isDeviceKey(raw: string): boolean {
  return /^[A-Za-z0-9+/]{43}=$/.test(raw);
}
</script>

<template>
  <div class="modal" @mousedown="overlay.onMousedown" @click="overlay.onClick">
    <div
      class="dialog wide scrolling"
      role="dialog"
      aria-modal="true"
      aria-labelledby="new-device-title"
    >
      <h2 id="new-device-title" class="dialog-title">{{ t("device.create") }}</h2>
      <p class="dialog-sub">{{ t("device.new.subtitle") }}</p>
      <div class="dialog-body">
        <div class="field">
          <label class="field-label" for="new-device-name">{{ t("config.device_name") }}</label>
          <input
            id="new-device-name"
            ref="nameInput"
            v-model="name"
            type="text"
            maxlength="64"
            :placeholder="t('config.device_name_placeholder')"
            autocomplete="off"
            :disabled="locked"
          />
        </div>

        <div class="field">
          <label class="field-label" for="new-device-key">{{ t("device.new.pubkey_label") }}</label>
          <input
            id="new-device-key"
            v-model="pubkey"
            type="text"
            :placeholder="t('device.new.pubkey_placeholder')"
            autocomplete="off"
            spellcheck="false"
            :disabled="locked"
          />
          <span class="hint">{{ t("device.new.pubkey_hint") }}</span>
        </div>

        <ConfigTemplateEditor
          v-if="templateReady"
          ref="editor"
          mode="template"
          :initial-text="template"
          :suggestion="suggestion"
          :devices="devices"
          :disabled="locked"
        />

        <div v-if="templateError" class="err">
          {{ templateError }}
          <button class="ghost" type="button" @click="loadTemplate">{{ t("common.retry") }}</button>
        </div>
        <div v-if="locked" class="key-box">
          <div class="key-label">
            <template v-if="address">
              {{ t("device.new.created_address_prefix") }}<code>{{ address }}</code
              >{{ t("device.new.created_suffix") }}
            </template>
            <template v-else
              >{{ t("device.new.created_prefix") }}{{ t("device.new.created_suffix") }}</template
            >
          </div>
        </div>
        <div v-if="error" class="err">{{ error }}</div>
      </div>
      <div class="dialog-actions">
        <button type="button" :disabled="busy" @click="emit('close')">
          {{ locked ? t("common.close") : t("common.cancel") }}
        </button>
        <button
          v-if="!locked"
          class="primary"
          type="button"
          :disabled="busy || !templateReady"
          @click="submit"
        >
          {{ busy ? t("common.creating") : t("device.create") }}
        </button>
      </div>
    </div>
  </div>
</template>
