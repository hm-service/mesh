<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { api, ApiError, type ReleasesPayload, type ServiceGroupView } from "../api";
import UpdatesView from "./UpdatesView.vue";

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

const title = computed(() => (editorPanel.value === "template" ? "EasyTier 配置模板" : "服务定义"));

const facts = computed(() =>
  editorPanel.value === "template"
    ? "TOML · DATA_DIR/peer.default.toml，缺失或空白时回退内置模板"
    : count.value
      ? "JSON · DATA_DIR/services.json · " + count.value + " 条 · hash " + hash.value
      : "JSON · DATA_DIR/services.json · 没有清单",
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
  if (loadError.value) return "读取失败";
  if (!loaded.value) return "读取中…";
  if (dirty.value) return "未保存的改动";
  const at = savedAt.value[editorPanel.value];
  return at ? "已保存 · " + at : "已保存";
});

/** 三个子项的标题与说明：垂直 tab 里只放标题，说明放在右侧面板顶部。 */
const PANELS: { id: Panel; label: string }[] = [
  { id: "template", label: "EasyTier 配置模板" },
  { id: "services", label: "服务定义" },
  { id: "updates", label: "客户端更新" },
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
    loadError.value = err instanceof Error ? err.message : "读取设置失败";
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
      errors.value.services = "不是合法的 JSON";
      return;
    }
    if (
      typeof parsed !== "object" ||
      parsed === null ||
      !Array.isArray((parsed as { groups?: unknown }).groups)
    ) {
      errors.value.services = "顶层必须是带 groups 数组的对象";
      return;
    }
    body = (parsed as { groups: ServiceGroupView[] }).groups;
  } else if (!templateDraft.value.text.trim()) {
    errors.value.template = "默认模板不能为空；留空保存不会改动现有模板。";
    return;
  }
  busy.value = true;
  try {
    if (name === "template") {
      const saved = await api.saveTemplate(templateDraft.value.text);
      templateDraft.value.base = templateDraft.value.text = saved.template;
      emit("toast", "默认模板已保存", "之后新建设备与「重置为模板」都用它", "ok");
    } else {
      const saved = await api.saveServices(body as ServiceGroupView[]);
      const savedForm = format(saved.groups);
      servicesDraft.value.base = servicesDraft.value.text = savedForm;
      hash.value = saved.hash;
      count.value = countOf(saved.groups);
      emit(
        "toast",
        "服务定义已保存",
        count.value ? "客户端下一轮心跳就会收到" : "清单已清空",
        "ok",
      );
    }
    savedAt.value[name] = nowHM();
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    errors.value[name] = err instanceof Error ? err.message : "保存失败";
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
        <h1 class="page-title">设置</h1>
        <p class="page-sub">
          控制面的全局配置：新建设备用到的 EasyTier
          模板、随心跳下发的服务清单，以及客户端发布的更新包。
        </p>
      </div>
    </div>

    <div class="settings-layout">
      <nav class="nav-tray settings-tabs" aria-label="设置子项">
        <button
          v-for="item in PANELS"
          :key="item.id"
          class="nav"
          :class="{ on: panel === item.id }"
          type="button"
          @click="select(item.id)"
        >
          {{ item.label }}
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
          <p class="hint">启动器与客户端包各自发布；客户端按自己上报的 platform 取对应工件。</p>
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
              模板里可以写占位符，例如
              <code v-pre>{{ IP }}</code>：新建设备时控制台把它们列成表单并预填建议值，
              提交前必须全部填完，落库的是填好的裸配置。只影响之后的新建设备与显式重置；已建设备的配置在设备详情里单独修改。
            </p>
            <div v-if="message" class="err">{{ message }}</div>
          </div>
          <footer class="section-foot">
            <span class="save-state" :class="{ 'is-dirty': dirty }">
              <span class="sdot"></span>{{ stateText }}
            </span>
            <div class="spacer"></div>
            <button v-if="dirty" class="ghost" type="button" @click="revert">放弃改动</button>
            <button class="primary" type="button" :disabled="!canSave" @click="save">
              {{ busy ? "保存中…" : "保存" }}
            </button>
          </footer>
        </section>
      </div>
    </div>
  </section>
</template>
