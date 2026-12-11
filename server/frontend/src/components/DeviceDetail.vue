<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  api,
  ApiError,
  type DeviceDetail,
  type DeviceSummary,
  type GroupView,
  type ReleasesPayload,
} from "../api";
import { copyText } from "../clipboard";
import { nowSec } from "../clock";
import { t } from "../i18n";
import {
  absTime,
  appStateClass,
  appStateLabel,
  configStateClass,
  configStateText,
  coreText,
  fixedAddress,
  identityText,
  meshDotClass,
  meshText,
  relTime,
} from "../format";
import ConfigEditDialog from "./ConfigEditDialog.vue";
import ConfirmDialog from "./ConfirmDialog.vue";

// devices 是控制台手上的设备列表：编辑配置时用它给地址撞车提示，不用另开接口。
const props = defineProps<{ id: string; groups: GroupView[]; devices: DeviceSummary[] }>();
const emit = defineEmits<{
  close: [];
  changed: [];
  toast: [title: string, message: string, kind: "ok" | "err"];
  unauthorized: [];
}>();

/** 与控制面 app.CredentialNoneCooldown 一致：冷却内重复签发只会重新计时。 */
const ROTATE_COOLDOWN_SECONDS = 300;

type ConfirmKind = "rotate" | "delete" | null;

const device = ref<DeviceDetail | null>(null);
const loading = ref(true);
const error = ref("");
const editing = ref(false);
// 换钥匙：把槽位指到另一把公钥。输入框默认收起，点「换钥匙」才展开。
const rebindOpen = ref(false);
const rebindKeyValue = ref("");
const rebindBusy = ref(false);
const confirm = ref<ConfirmKind>(null);
const rotating = ref(false);
const deleting = ref(false);
const actionError = ref("");
const savingAutoUpdate = ref(false);
// releases 只用于给「跟随发布包」标出当前生效值：取不到就不显示那半句。
const releases = ref<ReleasesPayload | null>(null);

/** 下拉框的三态取值：回落到 device.autoUpdate 的三个字符串。 */
const autoUpdateValue = computed(() => {
  const value = device.value?.autoUpdate;
  if (value === true) return "auto";
  if (value === false) return "manual";
  return "follow";
});

/** 包上的自动更新开关；该平台没有发布记录时为 null。 */
const packageAutoUpdate = computed<boolean | null>(() => {
  const platform = device.value?.lastPlatform ?? "";
  const release = releases.value?.releases.find((item) => item.platform === platform);
  return release ? release.autoUpdate : null;
});

/** autoUpdateHint 说明当前策略；「跟随」时点出实际生效的那一侧。 */
const autoUpdateHint = computed(() => {
  const value = device.value?.autoUpdate;
  if (value === true) return t("device.auto.hint_auto");
  if (value === false) return t("device.auto.hint_manual");
  const fromPackage = packageAutoUpdate.value;
  if (fromPackage === null) return t("device.auto.hint_unknown");
  return t("device.auto.hint_follow", {
    value: t(fromPackage ? "device.auto.value_auto" : "device.auto.value_manual"),
  });
});

const groupName = computed(() => {
  const group = props.groups.find((item) => item.id === device.value?.groupId);
  return group?.name ?? t("device.ungrouped");
});

const cooling = computed(() => {
  const credential = device.value?.credential;
  if (!credential) return false;
  return nowSec.value - credential.issuedAt < ROTATE_COOLDOWN_SECONDS;
});

const coolingMinutes = computed(() => {
  const credential = device.value?.credential;
  if (!credential) return 0;
  return Math.max(
    1,
    Math.ceil((credential.issuedAt + ROTATE_COOLDOWN_SECONDS - nowSec.value) / 60),
  );
});

const formal = computed(() => device.value?.identity === "formal");
// 解析失败时身份未知：既不能断言它是正式节点，也不能给它签凭据。
const identityUnknown = computed(() => device.value?.identity === "");

const rotateHint = computed(() => {
  if (identityUnknown.value) return t("device.rotate.hint_unknown");
  if (formal.value) return t("device.rotate.hint_formal");
  if (cooling.value) {
    return t("device.rotate.hint_cooling", {
      ago: relTime(device.value?.credential?.issuedAt ?? 0, nowSec.value),
      minutes: coolingMinutes.value,
    });
  }
  return t("device.rotate.hint");
});

const rotateDisabled = computed(() => identityUnknown.value || formal.value || cooling.value);

const credentialText = computed(() => {
  if (!device.value) return "—";
  if (identityUnknown.value) return t("device.detail.credential_unknown");
  if (formal.value) return t("device.detail.credential_formal");
  const credential = device.value.credential;
  if (!credential) return t("device.detail.credential_none");
  return t("device.detail.credential_issued", {
    ago: relTime(credential.issuedAt, nowSec.value),
    expires: absTime(credential.expiresAt),
  });
});

async function load() {
  loading.value = true;
  error.value = "";
  try {
    device.value = await api.getDevice(props.id);
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    error.value = err instanceof Error ? err.message : t("common.load_failed");
  } finally {
    loading.value = false;
  }
  // 发布记录只是给「跟随」补一句当前生效值，取不到不影响详情。
  try {
    releases.value = await api.getReleases();
  } catch {
    releases.value = null;
  }
}

/** changeAutoUpdate 写设备级覆盖：follow 是 null，auto/manual 是强制值。 */
async function changeAutoUpdate(event: Event) {
  if (!device.value || savingAutoUpdate.value) return;
  const choice = (event.target as HTMLSelectElement).value;
  const value = choice === "auto" ? true : choice === "manual" ? false : null;
  savingAutoUpdate.value = true;
  actionError.value = "";
  try {
    await api.updateDevice(device.value.id, device.value.name, device.value.configToml, value);
    device.value.autoUpdate = value;
    emit("toast", t("device.auto.saved_title"), autoUpdateHint.value, "ok");
    emit("changed");
  } catch (err) {
    // 没保存成功：把下拉拨回真实状态，别让界面停在没生效的选项上。
    (event.target as HTMLSelectElement).value = autoUpdateValue.value;
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    actionError.value = err instanceof Error ? err.message : t("common.save_failed");
  } finally {
    savingAutoUpdate.value = false;
  }
}

watch(() => props.id, load, { immediate: true });

function showError(err: unknown, fallback: string) {
  if (err instanceof ApiError && err.status === 401) {
    emit("unauthorized");
    return;
  }
  error.value = err instanceof Error ? err.message : fallback;
}

function forwardToast(title: string, message: string, kind: "ok" | "err") {
  emit("toast", title, message, kind);
}

function onSaved(next: DeviceDetail) {
  device.value = next;
  editing.value = false;
  emit("changed");
}

async function rebindKey() {
  if (!device.value || rebindBusy.value) return;
  const key = rebindKeyValue.value.trim();
  if (!key) {
    actionError.value = t("device.rebind.key_required");
    return;
  }
  rebindBusy.value = true;
  actionError.value = "";
  try {
    await api.rebindKey(device.value.id, key);
    rebindOpen.value = false;
    rebindKeyValue.value = "";
    await load();
    emit("changed");
    emit("toast", t("device.rebind.saved_title"), t("device.rebind.saved_message"), "ok");
  } catch (err) {
    showError(err, t("device.rebind.failed"));
  } finally {
    rebindBusy.value = false;
  }
}

async function copyPubkey() {
  if (!device.value?.pubkey) return;
  emit(
    "toast",
    (await copyText(device.value.pubkey)) ? t("common.copied") : t("common.copy_failed"),
    "",
    "ok",
  );
}

async function rotate() {
  if (!device.value || rotating.value) return;
  rotating.value = true;
  actionError.value = "";
  try {
    await api.rotateCredential(device.value.id);
    confirm.value = null;
    await load();
    emit("toast", t("device.rotate.issued_title"), t("device.rotate.issued_message"), "ok");
    emit("changed");
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    actionError.value = err instanceof Error ? err.message : t("device.rotate.issue_failed");
  } finally {
    rotating.value = false;
  }
}

async function remove() {
  if (!device.value || deleting.value) return;
  deleting.value = true;
  actionError.value = "";
  try {
    await api.deleteDevice(device.value.id);
    emit("toast", t("device.revoke.saved_title"), device.value.name, "ok");
    emit("changed");
    emit("close");
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    actionError.value = err instanceof Error ? err.message : t("device.revoke.failed");
  } finally {
    deleting.value = false;
  }
}
</script>

<template>
  <div class="dev-detail">
    <div v-if="loading" class="hint">{{ t("common.loading") }}</div>

    <template v-else-if="device">
      <section class="section">
        <header>{{ t("device.detail.info") }}</header>
        <div class="section-body">
          <div class="facts">
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_identity") }}</div>
              <div class="v">{{ identityText(device.identity) }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_mesh_address") }}</div>
              <div class="v">{{ fixedAddress(device) }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_device_id") }}</div>
              <div class="v mono">{{ device.id }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_hostname") }}</div>
              <div class="v">{{ device.hostname || "—" }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_group") }}</div>
              <div class="v">{{ groupName }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_last_ip") }}</div>
              <div class="v">{{ device.lastIp || "—" }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_platform") }}</div>
              <div class="v">{{ device.lastPlatform || "—" }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_config_hash") }}</div>
              <div class="v mono">{{ device.configHash }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_client") }}</div>
              <div class="v">
                <template v-if="device.lastAppVersion">
                  {{ device.lastAppVersion }}
                  <span :class="appStateClass(device)">{{
                    appStateLabel(device) || t("format.config_current")
                  }}</span>
                </template>
                <template v-else-if="device.appVersion">
                  <span class="muted">{{ t("format.not_reported") }}</span>
                  <span :class="appStateClass(device)">{{
                    appStateLabel(device) || t("format.app_stale")
                  }}</span>
                </template>
                <template v-else-if="device.lastPlatform">{{ t("format.not_released") }}</template>
                <template v-else>{{ t("format.platform_not_reported") }}</template>
              </div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_created_at") }}</div>
              <div class="v">{{ absTime(device.createdAt) }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_last_seen") }}</div>
              <div class="v">
                {{ device.lastSeenAt ? absTime(device.lastSeenAt) : t("format.never_connected") }}
              </div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_core") }}</div>
              <div class="v">{{ coreText(device) }}</div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_mesh") }}</div>
              <div class="v">
                <span :class="meshDotClass(device)" />
                {{ meshText(device) }}
              </div>
            </div>
            <div class="fact">
              <div class="k">{{ t("device.detail.fact_credential") }}</div>
              <div class="v">{{ credentialText }}</div>
            </div>
            <div class="fact wide">
              <div class="k">{{ t("device.detail.fact_pubkey") }}</div>
              <div class="v mono">
                {{ device.pubkey || "—" }}
                <button v-if="device.pubkey" class="ghost" type="button" @click="copyPubkey">
                  {{ t("common.copy") }}
                </button>
              </div>
            </div>
          </div>
        </div>
      </section>

      <div v-if="device.configError" class="callout">
        {{ t("device.detail.config_unparsable", { error: device.configError }) }}
      </div>

      <section class="section">
        <header>{{ t("device.detail.actions") }}</header>
        <div class="section-body">
          <div class="op-grid">
            <div class="op">
              <button type="button" @click="editing = true">
                {{ t("device.detail.edit_config") }}
              </button>
              <p class="hint">
                <span :class="configStateClass(device.configState)">{{
                  configStateText(device.configState)
                }}</span>
                · {{ t("device.detail.edit_config_hint") }}
              </p>
            </div>
            <div class="op">
              <button
                type="button"
                :disabled="rotateDisabled || rotating"
                @click="confirm = 'rotate'"
              >
                {{ t("device.detail.rotate") }}
              </button>
              <p class="hint">{{ rotateHint }}</p>
            </div>
            <div class="op">
              <button type="button" :disabled="rebindBusy" @click="rebindOpen = !rebindOpen">
                {{ t("device.detail.rebind") }}
              </button>
              <p class="hint">{{ t("device.detail.rebind_hint") }}</p>
            </div>
          </div>
          <div v-if="rebindOpen" class="key-box">
            <div class="key-label">{{ t("device.detail.rebind_label") }}</div>
            <div class="key-row">
              <input
                v-model="rebindKeyValue"
                type="text"
                :placeholder="t('device.detail.rebind_placeholder')"
                autocomplete="off"
                spellcheck="false"
              />
              <button type="button" :disabled="rebindBusy" @click="rebindKey">
                {{ rebindBusy ? t("common.submitting") : t("device.detail.rebind_confirm") }}
              </button>
            </div>
          </div>
        </div>
      </section>

      <section class="section">
        <header>{{ t("device.detail.update") }}</header>
        <div class="section-body">
          <div class="field">
            <label class="field-label" for="device-auto-update">
              {{ t("device.detail.auto_update") }}
            </label>
            <select
              id="device-auto-update"
              :value="autoUpdateValue"
              :disabled="savingAutoUpdate"
              @change="changeAutoUpdate"
            >
              <option value="follow">{{ t("device.auto.follow") }}</option>
              <option value="auto">{{ t("device.auto.always") }}</option>
              <option value="manual">{{ t("device.auto.manual") }}</option>
            </select>
            <p class="hint">{{ autoUpdateHint }}</p>
          </div>
        </div>
      </section>

      <div class="danger-zone">
        <button class="danger" type="button" @click="confirm = 'delete'">
          {{ t("device.detail.revoke") }}
        </button>
        <p class="hint">{{ t("device.detail.revoke_hint") }}</p>
      </div>
    </template>

    <div v-if="error" class="err">{{ error }}</div>
    <div v-if="actionError" class="err">{{ actionError }}</div>

    <ConfigEditDialog
      v-if="editing && device"
      :device="device"
      :devices="devices"
      @close="editing = false"
      @saved="onSaved"
      @toast="forwardToast"
      @unauthorized="emit('unauthorized')"
    />

    <ConfirmDialog
      v-if="confirm === 'rotate' && device"
      :title="t('device.detail.rotate')"
      :confirm-label="t('device.rotate.confirm')"
      :busy="rotating"
      @cancel="confirm = null"
      @confirm="rotate"
    >
      <p class="hint">{{ t("device.rotate.body", { name: device.name }) }}</p>
      <ul class="consequences">
        <li>{{ t("device.rotate.consequence_1") }}</li>
        <li>{{ t("device.rotate.consequence_2") }}</li>
        <li>{{ t("device.rotate.consequence_3") }}</li>
      </ul>
      <div v-if="device.status !== 'online'" class="callout">
        {{ t("device.rotate.offline") }}
      </div>
      <div v-if="device.credential" class="callout">
        {{
          t("device.rotate.last_issued", {
            time: absTime(device.credential.issuedAt),
            ago: relTime(device.credential.issuedAt, nowSec),
          })
        }}
      </div>
      <div v-if="actionError" class="err">{{ actionError }}</div>
    </ConfirmDialog>

    <ConfirmDialog
      v-if="confirm === 'delete' && device"
      :title="t('device.detail.revoke')"
      :confirm-label="t('device.detail.revoke')"
      danger
      :busy="deleting"
      @cancel="confirm = null"
      @confirm="remove"
    >
      <p>{{ t("device.revoke.body", { name: device.name }) }}</p>
      <div v-if="actionError" class="err">{{ actionError }}</div>
    </ConfirmDialog>
  </div>
</template>
