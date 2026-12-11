<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { api, ApiError, type ReleasesPayload, type ServiceGroupView } from "../api";
import UpdatesView from "./UpdatesView.vue";
import { t } from "../i18n";

// 设置页有三个子项：EasyTier 模板、服务定义、客户端更新。前两个是本地草稿，切换不丢；
// 客户端更新自己有取数与提交逻辑，作为组件嵌在右侧面板里。
// 子项切换由父级持有（离开设置页再回来保持原位置），这里只上报选择。

type Panel = "template" | "services" | "updates";
type EditorPanel = "template" | "services";

const props = defineProps<{ panel: Panel; releases: ReleasesPayload | null }>();

const emit = defineEmits<{
  select: [panel: Panel];
  saved: [releases: ReleasesPayload];
  refresh: [];
  toast: [title: string, message: string, kind: "ok" | "err"];
  unauthorized: [];
}>();

interface Draft {
  /** 上次从服务端读到或保存成功的内容，作为「放弃改动」与脏判定的基线。 */
  base: string;
  text: string;
}

const templateDraft = ref<Draft>({ base: "", text: "" });
const servicesDraft = ref<Draft>({ base: "", text: "" });
const hash = ref("");
const count = ref(0);
const savedAt = ref<Record<EditorPanel, string>>({ template: "", services: "" });
const errors = ref<Record<EditorPanel, string>>({ template: "", services: "" });
const loadError = ref("");
const loaded = ref(false);
const busy = ref(false);

/** 编辑类子项（模板/服务）的当前项；面板停在更新页时按模板处理，不参与渲染。 */
const editorPanel = computed<EditorPanel>(() =>
  props.panel === "services" ? "services" : "template",
);

const title = computed(() =>
  t(editorPanel.value === "template" ? "settings.panel_template" : "settings.panel_services"),
);

const facts = computed(() =>
  editorPanel.value === "template"
    ? t("settings.facts_template")
    : count.value
      ? t("settings.facts_services", { count: count.value, hash: hash.value })
      : t("settings.facts_services_empty"),
);

const draft = computed(() =>
  editorPanel.value === "template" ? templateDraft.value : servicesDraft.value,
);
const dirty = computed(() => draft.value.text !== draft.value.base);
const message = computed(() => loadError.value || errors.value[editorPanel.value]);
const canSave = computed(() => loaded.value && !busy.value && dirty.value);
const templateDirty = computed(() => templateDraft.value.text !== templateDraft.value.base);
const servicesDirty = computed(() => servicesDraft.value.text !== servicesDraft.value.base);

// 草稿状态只活在这个组件里：离开设置页即卸载。父级在切走前用它决定要不要拦一下，
// 免得顶栏一切换就把没保存的模板/服务定义静默丢掉。
defineExpose({ hasDraft: () => templateDirty.value || servicesDirty.value });

const stateText = computed(() => {
  if (loadError.value) return t("settings.state_load_failed");
  if (!loaded.value) return t("common.loading_short");
  if (dirty.value) return t("settings.state_dirty");
  const at = savedAt.value[editorPanel.value];
  return at ? t("settings.state_saved_at", { time: at }) : t("settings.state_saved");
});

/** 三个子项的标题与说明：垂直 tab 里只放标题，说明放在右侧面板顶部。 */
const PANELS: { id: Panel; labelKey: string }[] = [
  { id: "template", labelKey: "settings.panel_template" },
  { id: "services", labelKey: "settings.panel_services" },
  { id: "updates", labelKey: "settings.panel_updates" },
];

function select(panel: Panel) {
  emit("select", panel);
}

// 编辑框里就是 DATA_DIR/services.json 的内容：外层带 groups，与保存请求同形。
function format(groups: ServiceGroupView[]): string {
  return JSON.stringify({ groups }, null, 2);
}

// 清单是一组分组，条数跨组累加；hash 由服务端算，前端只显示。
function countOf(groups: ServiceGroupView[]): number {
  return groups.reduce((total, group) => total + group.services.length, 0);
}

function nowHM(): string {
  const now = new Date();
  return String(now.getHours()).padStart(2, "0") + ":" + String(now.getMinutes()).padStart(2, "0");
}

// 两份数据并行取：设置页只有这一次读取，两个子项都是本地草稿。
onMounted(async () => {
  try {
    const [savedTemplate, savedServices] = await Promise.all([api.template(), api.services()]);
    templateDraft.value = { base: savedTemplate.template, text: savedTemplate.template };
    const initialForm = format(savedServices.groups);
    servicesDraft.value = { base: initialForm, text: initialForm };
    hash.value = savedServices.hash;
    count.value = countOf(savedServices.groups);
    loaded.value = true;
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    loadError.value = err instanceof Error ? err.message : t("settings.load_failed");
  }
});

async function save() {
  if (busy.value || !loaded.value) return;
  const name = editorPanel.value;
  errors.value[name] = "";
  let body: ServiceGroupView[] | null = null;
  if (name === "services") {
    let parsed: unknown;
    try {
      parsed = JSON.parse(servicesDraft.value.text);
    } catch {
      errors.value.services = t("settings.invalid_json");
      return;
    }
    if (
      typeof parsed !== "object" ||
      parsed === null ||
      !Array.isArray((parsed as { groups?: unknown }).groups)
    ) {
      errors.value.services = t("settings.invalid_shape");
      return;
    }
    body = (parsed as { groups: ServiceGroupView[] }).groups;
  } else if (!templateDraft.value.text.trim()) {
    errors.value.template = t("settings.empty_template");
    return;
  }
  busy.value = true;
  try {
    if (name === "template") {
      const saved = await api.saveTemplate(templateDraft.value.text);
      templateDraft.value.base = templateDraft.value.text = saved.template;
      emit("toast", t("settings.template_saved_title"), t("settings.template_saved_message"), "ok");
    } else {
      const saved = await api.saveServices(body as ServiceGroupView[]);
      const savedForm = format(saved.groups);
      servicesDraft.value.base = servicesDraft.value.text = savedForm;
      hash.value = saved.hash;
      count.value = countOf(saved.groups);
      emit(
        "toast",
        t("settings.services_saved_title"),
        count.value ? t("settings.services_saved_message") : t("settings.services_cleared"),
        "ok",
      );
    }
    savedAt.value[name] = nowHM();
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    errors.value[name] = err instanceof Error ? err.message : t("common.save_failed");
  } finally {
    busy.value = false;
  }
}

function revert() {
  draft.value.text = draft.value.base;
  errors.value[editorPanel.value] = "";
}
</script>

<template>
  <section class="page settings-page">
    <div class="page-head">
      <div>
        <h1 class="page-title">{{ t("settings.title") }}</h1>
        <p class="page-sub">{{ t("settings.subtitle") }}</p>
      </div>
    </div>

    <div class="settings-layout">
      <nav class="nav-tray settings-tabs" :aria-label="t('settings.tabs_label')">
        <button
          v-for="item in PANELS"
          :key="item.id"
          class="nav"
          :class="{ on: panel === item.id }"
          type="button"
          @click="select(item.id)"
        >
          {{ t(item.labelKey) }}
          <span
            v-if="item.id === 'template' && templateDirty"
            class="sdirty"
            aria-hidden="true"
          ></span>
          <span
            v-if="item.id === 'services' && servicesDirty"
            class="sdirty"
            aria-hidden="true"
          ></span>
        </button>
      </nav>

      <div class="settings-body">
        <template v-if="panel === 'updates'">
          <p class="hint">{{ t("settings.updates_hint") }}</p>
          <UpdatesView
            :releases="releases"
            @saved="emit('saved', $event)"
            @refresh="emit('refresh')"
            @toast="(title, message, kind) => emit('toast', title, message, kind)"
            @unauthorized="emit('unauthorized')"
          />
        </template>

        <section v-else class="section settings-card">
          <header>
            {{ title }}
            <span class="end">{{ facts }}</span>
          </header>
          <div class="section-body">
            <textarea
              v-if="editorPanel === 'template'"
              v-model="templateDraft.text"
              class="template-editor"
              spellcheck="false"
            />
            <textarea
              v-else
              v-model="servicesDraft.text"
              class="template-editor"
              spellcheck="false"
            />
            <p v-if="editorPanel === 'template'" class="hint">
              {{ t("settings.template_hint_before") }}<code v-pre>{{ IP }}</code
              >{{ t("settings.template_hint_after") }}
            </p>
            <div v-if="message" class="err">{{ message }}</div>
          </div>
          <footer class="section-foot">
            <span class="save-state" :class="{ 'is-dirty': dirty }">
              <span class="sdot"></span>{{ stateText }}
            </span>
            <div class="spacer"></div>
            <button v-if="dirty" class="ghost" type="button" @click="revert">
              {{ t("common.discard") }}
            </button>
            <button class="primary" type="button" :disabled="!canSave" @click="save">
              {{ busy ? t("common.saving") : t("common.save") }}
            </button>
          </footer>
        </section>
      </div>
    </div>
  </section>
</template>
