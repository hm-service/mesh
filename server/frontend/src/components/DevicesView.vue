<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, ref, watch } from "vue";
import Sortable from "sortablejs";
import { api, ApiError, type DevicePlacement, type DeviceSummary, type GroupView } from "../api";
import DeviceDetail from "./DeviceDetail.vue";
import DeviceGroupHead from "./DeviceGroupHead.vue";
import DeviceRow from "./DeviceRow.vue";
import { t } from "../i18n";

const props = defineProps<{ devices: DeviceSummary[]; groups: GroupView[] }>();
const emit = defineEmits<{
  create: [];
  refresh: [];
  toast: [title: string, message: string, kind: "ok" | "err"];
  unauthorized: [];
}>();

interface Section {
  id: number;
  name: string;
  devices: DeviceSummary[];
  online: number;
  offline: number;
}

const localDevices = ref<DeviceSummary[]>([]);
const localGroups = ref<GroupView[]>([]);
const creatingGroup = ref(false);
const newGroupName = ref("");
const editingGroup = ref<number | null>(null);
const editingName = ref("");
const confirmingGroup = ref<number | null>(null);
const busy = ref(false);
const dragging = ref(false);
const draggingGroups = ref(false);
// 折叠只在当前视图内有效：服务端没有这个字段，刷新后恢复全部展开。
const collapsed = ref<number[]>([]);
// 详情在行下方就地展开，同一时刻只展开一台。
const expandedId = ref<string | null>(null);
const groupList = ref<HTMLElement | null>(null);

const sortables = new Map<number, Sortable>();
let groupSortable: Sortable | null = null;

/** 自动滚动热区：指针进内容区上下边缘这么多像素内开始滚。 */
const SCROLL_EDGE = 110;
interface DragOrigin {
  item: HTMLElement;
  parent: HTMLElement;
  /** 起点下一位；收起详情时它可能被 Vue 摘掉，因此另记一份下标兜底。 */
  next: Node | null;
  index: number;
}
let dragOrigin: DragOrigin | null = null;
let groupDragOrigin: DragOrigin | null = null;
/**
 * 拖动中指针的实时位置。SortableJS 自动滚动时回调 scrollFn 用的还是最初那个 pointermove
 * 事件，坐标是冻结的；滚动的速度与落点都只能按这里记的值算。
 */
const pointer = { x: 0, y: 0 };

function trackPointer(event: PointerEvent) {
  pointer.x = event.clientX;
  pointer.y = event.clientY;
}
let highlighted: Element | null = null;
let lastDragEnd = 0;

/** 未分组固定在第一个分区，其余按 position 排列。 */
const sections = computed<Section[]>(() => {
  const groups = [...localGroups.value].sort((a, b) => a.position - b.position || a.id - b.id);
  const buckets = new Map<number, DeviceSummary[]>();
  buckets.set(0, []);
  for (const group of groups) buckets.set(group.id, []);
  for (const device of localDevices.value) {
    const bucket = buckets.get(device.groupId) ?? buckets.get(0);
    bucket?.push(device);
  }
  const build = (id: number, name: string): Section => {
    // position 相同的设备保持服务端返回的创建顺序。
    const devices = [...(buckets.get(id) ?? [])].sort((a, b) => a.position - b.position);
    return {
      id,
      name,
      devices,
      online: devices.filter((device) => device.status === "online").length,
      offline: devices.filter((device) => device.status === "offline").length,
    };
  };
  return [build(0, t("device.ungrouped")), ...groups.map((group) => build(group.id, group.name))];
});

const pinned = computed<Section>(() => sections.value[0]!);
const groupSections = computed(() => sections.value.slice(1));

const stats = computed(() => {
  const total = localDevices.value.length;
  const online = localDevices.value.filter((device) => device.status === "online").length;
  return {
    total,
    online,
    offline: localDevices.value.filter((device) => device.status === "offline").length,
    outdated: localDevices.value.filter(
      (device) => !!device.appVersion && device.appState !== "current",
    ).length,
  };
});

const allOffline = computed(() => stats.value.total > 0 && stats.value.online === 0);

watch(
  () => props.devices,
  (next) => {
    if (dragging.value || draggingGroups.value || busy.value) return;
    localDevices.value = next.map((device) => ({ ...device }));
    // 设备从空变成非空时列表才出现，新容器要补挂拖拽。
    void nextTick(() => mountSortables());
  },
  { immediate: true },
);

watch(
  () => props.groups,
  (next) => {
    if (dragging.value || draggingGroups.value || busy.value) return;
    localGroups.value = next.map((group) => ({ ...group }));
    const ids = new Set(next.map((group) => group.id));
    collapsed.value = collapsed.value.filter((id) => id === 0 || ids.has(id));
    void nextTick(() => {
      mountGroupSortable();
      mountSortables();
    });
  },
  { immediate: true },
);

watch(busy, (value) => {
  for (const instance of sortables.values()) instance.option("disabled", value);
  groupSortable?.option("disabled", value);
});

function mountSortables() {
  if (dragging.value || draggingGroups.value) return;
  const seen = new Set<number>();
  for (const element of document.querySelectorAll<HTMLElement>("[data-sortable-group]")) {
    const groupId = Number(element.dataset.sortableGroup);
    seen.add(groupId);
    if (sortables.has(groupId)) continue;
    sortables.set(
      groupId,
      Sortable.create(element, {
        // 只有设备行能在分组之间搬，整块分组不会被塞进某个分组里。
        group: {
          name: "devices",
          pull: true,
          put: (_to: Sortable, _from: Sortable, element: HTMLElement) =>
            element.matches("[data-device-id]"),
        },
        draggable: "[data-device-id]",
        handle: "[data-device-handle]",
        ghostClass: "drag-ghost",
        chosenClass: "drag-chosen",
        animation: 120,
        // 原生 HTML5 拖拽只会滚动窗口，而这个面板唯一的滚动容器是 .content：改用 pointer
        // 模拟拖拽，滚动才能由 scrollFn 接管，滚动后落点也会跟着重算。
        forceFallback: true,
        fallbackOnBody: true,
        fallbackTolerance: 4,
        fallbackClass: "drag-fallback",
        scroll: true,
        scrollSensitivity: SCROLL_EDGE,
        scrollSpeed: 10,
        scrollFn: autoScroll,
        onStart: (event) => {
          dragging.value = true;
          document
            .querySelector<HTMLElement>(".drag-ghost")
            ?.setAttribute("data-hint", t("device.drop_hint"));
          // 展开的详情块是拖拽项的兄弟节点，拖起来只会碍事：一开始拖就收起。
          expandedId.value = null;
          dragOrigin = {
            item: event.item,
            parent: event.from,
            next: event.item.nextSibling,
            index: [...event.from.children].indexOf(event.item),
          };
        },
        onMove: (event) => {
          highlightGroup(event.to);
          return true;
        },
        onEnd: () => finishDrag(),
      }),
    );
  }
  for (const [groupId, instance] of sortables) {
    if (seen.has(groupId)) continue;
    instance.destroy();
    sortables.delete(groupId);
  }
}

function mountGroupSortable() {
  const element = groupList.value;
  if (!element) {
    groupSortable?.destroy();
    groupSortable = null;
    return;
  }
  if (groupSortable?.el === element) return;
  groupSortable?.destroy();
  groupSortable = Sortable.create(element, {
    group: {
      name: "sections",
      pull: true,
      put: (_to: Sortable, _from: Sortable, node: HTMLElement) => node.classList.contains("group"),
    },
    draggable: ".group",
    handle: "[data-group-handle]",
    ghostClass: "group-ghost",
    chosenClass: "group-chosen",
    animation: 150,
    forceFallback: true,
    fallbackOnBody: true,
    fallbackTolerance: 4,
    fallbackClass: "drag-fallback",
    scroll: true,
    scrollSensitivity: SCROLL_EDGE,
    scrollSpeed: 10,
    scrollFn: autoScroll,
    onStart: (event) => {
      draggingGroups.value = true;
      editingGroup.value = null;
      confirmingGroup.value = null;
      clearHighlight();
      expandedId.value = null;
      groupDragOrigin = {
        item: event.item,
        parent: event.from,
        next: event.item.nextSibling,
        index: [...event.from.children].indexOf(event.item),
      };
    },
    onEnd: () => finishGroupDrag(),
  });
}

/** 拖动时高亮落点所在的分组卡片。 */
function highlightGroup(target: HTMLElement | null) {
  const group = target?.closest(".group") ?? null;
  if (group === highlighted) return;
  highlighted?.classList.remove("drop-target");
  highlighted = group;
  highlighted?.classList.add("drop-target");
}

function clearHighlight() {
  highlighted?.classList.remove("drop-target");
  highlighted = null;
}

/**
 * 指针下面的分组卡片。指针落在两组之间的空白或列表末尾的新建入口上时，按卡片矩形的
 * 距离取最近的一张——拖到屏幕底部想让设备进最后一组，指针通常就停在这类空白上。
 */
function groupNearPointer(): HTMLElement | null {
  for (const element of document.elementsFromPoint(pointer.x, pointer.y)) {
    const group = element.closest<HTMLElement>(".group");
    if (group) return group;
  }
  let best: HTMLElement | null = null;
  let nearest = Number.POSITIVE_INFINITY;
  for (const group of document.querySelectorAll<HTMLElement>(".group")) {
    const rect = group.getBoundingClientRect();
    const dx = pointer.x < rect.left ? rect.left - pointer.x : Math.max(0, pointer.x - rect.right);
    const dy = pointer.y < rect.top ? rect.top - pointer.y : Math.max(0, pointer.y - rect.bottom);
    const distance = dx * dx + dy * dy;
    if (distance < nearest) {
      nearest = distance;
      best = group;
    }
  }
  return best;
}

/**
 * SortableJS 的 scrollFn：它在内建的自动滚动循环里按固定间隔回调，步长随指针到边缘的距离
 * 平方增长。返回空值即跳过它自带的 scrollBy，滚动完全由这里接管。
 *
 * 滚动时指针没动、内容在动，SortableJS 只在收到 pointermove 时才回调 onMove，落点高亮会
 * 停在滚动前那一组上。所以每滚一帧都按指针重新认一次目标组。
 */
function autoScroll(
  _offsetX: number,
  _offsetY: number,
  originalEvent: Event,
  _touchEvt: TouchEvent,
  target: HTMLElement,
) {
  void originalEvent;
  const box = target.getBoundingClientRect();
  const y = pointer.y;
  let direction = 0;
  let distance = 0;
  if (y < box.top + SCROLL_EDGE) {
    direction = -1;
    distance = box.top + SCROLL_EDGE - y;
  } else if (y > box.bottom - SCROLL_EDGE) {
    direction = 1;
    distance = y - (box.bottom - SCROLL_EDGE);
  }
  if (!direction) return;
  const ratio = Math.min(1, distance / SCROLL_EDGE);
  target.scrollTop += direction * (2 + 32 * ratio * ratio);
  // 只有设备拖拽会把某个分组当落点；拖分组本身时不要点亮任何卡片。
  if (dragging.value) highlightGroup(groupNearPointer());
}

/** 读取拖动后的 DOM 顺序；分组顺序来自当前 sections。 */
function readLayout(): DevicePlacement[] | null {
  const layout: DevicePlacement[] = [];
  for (const section of sections.value) {
    const element = document.querySelector<HTMLElement>(`[data-sortable-group="${section.id}"]`);
    if (!element) return null;
    let position = 0;
    for (const row of element.querySelectorAll<HTMLElement>("[data-device-id]")) {
      const id = row.dataset.deviceId;
      if (id) layout.push({ id, groupId: section.id, position: position++ });
    }
  }
  return layout;
}

/** 把 Sortable 挪过的节点放回原处，让 Vue 从一致的 DOM 出发重排。 */
function restoreItem(origin: DragOrigin | null) {
  if (!origin) return;
  const anchor =
    origin.next && origin.next.parentNode === origin.parent
      ? origin.next
      : (origin.parent.children[origin.index] ?? null);
  origin.parent.insertBefore(origin.item, anchor);
}

/** 松手位置落在哪一组、组内第几位；判定与拖拽高亮完全一致。 */
function dropAtPointer(draggedId: string): { groupId: number; index: number } | null {
  let group: HTMLElement | null = null;
  for (const element of document.elementsFromPoint(pointer.x, pointer.y)) {
    // 被拖起来的那一行盖在指针下面，跳过它与它的子节点。
    if (element.closest(`[data-device-id="${draggedId}"]`)) continue;
    group = element.closest<HTMLElement>(".group");
    if (group) break;
  }
  group ??= groupNearPointer();
  if (!group) return null;
  const rows = [...group.querySelectorAll<HTMLElement>("[data-device-id]")].filter(
    (row) => row.dataset.deviceId !== draggedId,
  );
  let index = rows.length;
  for (let i = 0; i < rows.length; i++) {
    const rect = rows[i].getBoundingClientRect();
    if (pointer.y < rect.top + rect.height / 2) {
      index = i;
      break;
    }
  }
  return { groupId: Number(group.dataset.groupId), index };
}

/** 把被拖设备插到目标组第 index 位，其余设备按当前顺序重新编号。 */
function layoutAfterDrop(draggedId: string, groupId: number, index: number): DevicePlacement[] {
  const dragged = localDevices.value.find((device) => device.id === draggedId);
  if (!dragged) return [];
  const layout: DevicePlacement[] = [];
  for (const section of sections.value) {
    const devices = section.devices.filter((device) => device.id !== draggedId);
    if (section.id === groupId) devices.splice(Math.min(index, devices.length), 0, dragged);
    devices.forEach((device, position) =>
      layout.push({ id: device.id, groupId: section.id, position }),
    );
  }
  return layout;
}

function finishDrag() {
  const origin = dragOrigin;
  dragOrigin = null;
  const draggedId = origin?.item.dataset.deviceId ?? null;
  // SortableJS 的落点是拿缓存的 pointermove 坐标算的：滚动时指针没动，那个坐标停在滚动
  // 之前，落点会漂到别的组。一律按拖动中实时记录的指针重算。
  const drop = draggedId ? dropAtPointer(draggedId) : null;
  const layout =
    draggedId && drop ? layoutAfterDrop(draggedId, drop.groupId, drop.index) : readLayout();
  // Sortable 已经移动了真实 DOM，而 Vue 的 vnode 仍记得旧位置。先把节点放回
  // 原处，再让响应式数据驱动重排；提交失败时数据回滚即可恢复原样。
  restoreItem(origin);
  dragging.value = false;
  clearHighlight();
  lastDragEnd = Date.now();
  if (!layout?.length) return;
  // 落进折叠的分组里，就把那一组展开，让用户看到搬过去的结果。
  const target = layout.find((entry) => entry.id === draggedId);
  if (target) collapsed.value = collapsed.value.filter((id) => id !== target.groupId);
  void saveLayout(layout);
}

function applyLayout(layout: DevicePlacement[]) {
  const byId = new Map(localDevices.value.map((device) => [device.id, device]));
  for (const entry of layout) {
    const device = byId.get(entry.id);
    if (!device) continue;
    device.groupId = entry.groupId;
    device.position = entry.position;
  }
  localDevices.value = [...localDevices.value];
}

async function saveLayout(layout: DevicePlacement[]) {
  const snapshot = localDevices.value.map((device) => ({ ...device }));
  applyLayout(layout);
  busy.value = true;
  try {
    await api.saveLayout(layout);
  } catch (err) {
    localDevices.value = snapshot;
    if (err instanceof ApiError && err.status === 401) {
      emit("unauthorized");
      return;
    }
    emit(
      "toast",
      t("device.sort_failed"),
      err instanceof Error ? err.message : t("common.please_retry"),
      "err",
    );
  } finally {
    busy.value = false;
  }
}

/** 分组顺序同样落在服务端的 group.position 上，拖动后逐个提交新位置。 */
function readGroupOrder(): number[] {
  const element = groupList.value;
  if (!element) return [];
  return [...element.children]
    .map((child) => Number((child as HTMLElement).dataset.groupId))
    .filter((id) => Number.isFinite(id));
}

function finishGroupDrag() {
  const origin = groupDragOrigin;
  groupDragOrigin = null;
  const order = readGroupOrder();
  restoreItem(origin);
  draggingGroups.value = false;
  if (order.length) void saveGroupOrder(order);
}

function applyGroupOrder(order: number[]) {
  const byId = new Map(localGroups.value.map((group) => [group.id, group]));
  order.forEach((id, position) => {
    const group = byId.get(id);
    if (group) group.position = position;
  });
  localGroups.value = [...localGroups.value];
}

async function saveGroupOrder(order: number[]) {
  const snapshot = localGroups.value.map((group) => ({ ...group }));
  const previous = new Map(localGroups.value.map((group) => [group.id, group.position]));
  const changes = order
    .map((id, position) => ({ id, position }))
    .filter((entry) => previous.get(entry.id) !== entry.position);
  applyGroupOrder(order);
  if (!changes.length) return;
  busy.value = true;
  try {
    await Promise.all(
      changes.map((entry) => api.updateGroup(entry.id, { position: entry.position })),
    );
  } catch (err) {
    localGroups.value = snapshot;
    reportError(err, t("device.group.order_failed"));
  } finally {
    busy.value = false;
  }
}

function isCollapsed(id: number): boolean {
  return collapsed.value.includes(id);
}

function toggleCollapse(id: number) {
  collapsed.value = isCollapsed(id)
    ? collapsed.value.filter((value) => value !== id)
    : [...collapsed.value, id];
}

function toggleDevice(id: string) {
  // 拖拽松手后浏览器还会补一个 click；刚拖过就不要再展开详情。
  if (Date.now() - lastDragEnd < 250) return;
  expandedId.value = expandedId.value === id ? null : id;
}

function forwardToast(title: string, message: string, kind: "ok" | "err") {
  emit("toast", title, message, kind);
}

function onDetailChanged() {
  emit("refresh");
}

function onEscape(event: KeyboardEvent) {
  if (event.key === "Escape" && expandedId.value) expandedId.value = null;
}

function reportError(err: unknown, title: string) {
  if (err instanceof ApiError && err.status === 401) {
    emit("unauthorized");
    return;
  }
  emit("toast", title, err instanceof Error ? err.message : "", "err");
}

function beginCreateGroup() {
  creatingGroup.value = true;
  newGroupName.value = "";
}

function cancelCreateGroup() {
  creatingGroup.value = false;
  newGroupName.value = "";
}

async function createGroup() {
  const name = newGroupName.value.trim();
  if (!name) return;
  try {
    await api.createGroup(name);
    newGroupName.value = "";
    creatingGroup.value = false;
    emit("refresh");
  } catch (err) {
    reportError(err, t("device.group.create_failed"));
  }
}

function startRename(section: Section) {
  editingGroup.value = section.id;
  editingName.value = section.name;
  confirmingGroup.value = null;
}

async function submitRename(section: Section) {
  if (editingGroup.value !== section.id) return;
  const name = editingName.value.trim();
  editingGroup.value = null;
  if (!name || name === section.name) return;
  try {
    await api.updateGroup(section.id, { name });
    emit("refresh");
  } catch (err) {
    reportError(err, t("device.group.rename_failed"));
  }
}

async function removeGroup(section: Section) {
  try {
    await api.deleteGroup(section.id);
    confirmingGroup.value = null;
    emit("refresh");
  } catch (err) {
    reportError(err, t("device.group.delete_failed"));
  }
}

onMounted(() => {
  mountSortables();
  mountGroupSortable();
  window.addEventListener("keydown", onEscape);
  window.addEventListener("pointermove", trackPointer, true);
});

// 新建分组、设备从空变非空都会让新的 .rows 出现；每次更新补挂一次，幂等。
onUpdated(() => {
  mountGroupSortable();
  mountSortables();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onEscape);
  window.removeEventListener("pointermove", trackPointer, true);
  for (const instance of sortables.values()) instance.destroy();
  sortables.clear();
  groupSortable?.destroy();
  groupSortable = null;
});
</script>

<template>
  <section class="page devices-page">
    <div class="page-head">
      <div>
        <h1 class="page-title">{{ t("device.title") }}</h1>
        <div class="page-sub">{{ t("device.subtitle") }}</div>
      </div>
      <div class="page-actions">
        <button
          class="btn"
          type="button"
          :title="t('device.refresh_hint')"
          @click="emit('refresh')"
        >
          {{ t("common.refresh") }}
        </button>
        <button class="primary" type="button" @click="emit('create')">
          {{ t("device.create") }}
        </button>
      </div>
    </div>

    <div class="metrics">
      <div>
        <span class="metric-k">{{ t("device.metrics.devices") }}</span>
        <span class="metric-v">{{ stats.total }}</span>
        <span class="metric-n">{{
          t("device.metrics.groups", { count: localGroups.length })
        }}</span>
      </div>
      <div>
        <span class="metric-k">{{ t("device.metrics.online") }}</span>
        <span class="metric-v">{{ stats.online }}</span>
        <span class="metric-n">{{ t("device.metrics.online_hint") }}</span>
      </div>
      <div>
        <span class="metric-k">{{ t("device.metrics.offline") }}</span>
        <span class="metric-v">{{ stats.offline }}</span>
        <span class="metric-n">{{ t("device.metrics.offline_hint") }}</span>
      </div>
      <div>
        <span class="metric-k">{{ t("format.app_stale") }}</span>
        <span class="metric-v" :class="{ warn: stats.outdated }">{{ stats.outdated }}</span>
        <span class="metric-n">{{ t("device.metrics.outdated_hint") }}</span>
      </div>
    </div>

    <div v-if="allOffline" class="notice warn">
      <svg
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <path d="M8 2.2 14.4 13.4H1.6z" stroke-linejoin="round" />
        <path d="M8 6.4v3" />
        <circle cx="8" cy="11.4" r="0.5" fill="currentColor" />
      </svg>
      <div>
        <b>{{ t("device.offline_notice.title") }}</b>
        <span>{{ t("device.offline_notice.body") }}</span>
      </div>
    </div>

    <template v-if="localDevices.length">
      <div class="groups">
        <section class="group" :data-group-id="0" :class="{ collapsed: isCollapsed(0) }">
          <DeviceGroupHead
            pinned
            :name="pinned.name"
            :count="pinned.devices.length"
            :online="pinned.online"
            :offline="pinned.offline"
            :collapsed="isCollapsed(0)"
            @toggle="toggleCollapse(0)"
          />
          <div
            v-show="!isCollapsed(0) || dragging"
            class="rows"
            :data-sortable-group="0"
            :data-group-name="pinned.name"
          >
            <div v-if="!pinned.devices.length" class="rows-empty" :class="{ active: dragging }">
              <svg
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                stroke-width="1.5"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <path d="M8 3v10M3 8h10" />
              </svg>
              <span>{{
                dragging ? t("device.drop_into", { name: pinned.name }) : t("device.drop_empty")
              }}</span>
            </div>
            <template v-for="device in pinned.devices" :key="device.id">
              <DeviceRow
                :device="device"
                :expanded="expandedId === device.id"
                @open="toggleDevice"
              />
              <DeviceDetail
                v-if="expandedId === device.id"
                :id="device.id"
                :groups="localGroups"
                :devices="localDevices"
                @close="expandedId = null"
                @changed="onDetailChanged"
                @toast="forwardToast"
                @unauthorized="emit('unauthorized')"
              />
            </template>
          </div>
        </section>

        <div ref="groupList" class="group-list">
          <section
            v-for="section in groupSections"
            :key="section.id"
            class="group"
            :data-group-id="section.id"
            :class="{ collapsed: isCollapsed(section.id) }"
          >
            <DeviceGroupHead
              v-model:editing-name="editingName"
              :name="section.name"
              :count="section.devices.length"
              :online="section.online"
              :offline="section.offline"
              :collapsed="isCollapsed(section.id)"
              :editing="editingGroup === section.id"
              :confirming="confirmingGroup === section.id"
              @toggle="toggleCollapse(section.id)"
              @rename="startRename(section)"
              @submit="submitRename(section)"
              @cancel="editingGroup = null"
              @remove="confirmingGroup = section.id"
              @confirm-remove="removeGroup(section)"
              @cancel-remove="confirmingGroup = null"
            />
            <div
              v-show="!isCollapsed(section.id) || dragging"
              class="rows"
              :data-sortable-group="section.id"
              :data-group-name="section.name"
            >
              <div v-if="!section.devices.length" class="rows-empty" :class="{ active: dragging }">
                <svg
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d="M8 3v10M3 8h10" />
                </svg>
                <span>{{
                  dragging ? t("device.drop_into", { name: section.name }) : t("device.drop_empty")
                }}</span>
              </div>
              <template v-for="device in section.devices" :key="device.id">
                <DeviceRow
                  :device="device"
                  :expanded="expandedId === device.id"
                  @open="toggleDevice"
                />
                <DeviceDetail
                  v-if="expandedId === device.id"
                  :id="device.id"
                  :groups="localGroups"
                  :devices="localDevices"
                  @close="expandedId = null"
                  @changed="onDetailChanged"
                  @toast="forwardToast"
                  @unauthorized="emit('unauthorized')"
                />
              </template>
            </div>
          </section>
        </div>

        <button v-if="!creatingGroup" class="group-add" type="button" @click="beginCreateGroup">
          <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            aria-hidden="true"
          >
            <path d="M8 3.2v9.6M3.2 8h9.6" />
          </svg>
          {{ t("device.group.create") }}
        </button>
        <form v-else class="inline-form group-add-form" @submit.prevent="createGroup">
          <span class="group-add-label">{{ t("device.group.create") }}</span>
          <input
            v-model="newGroupName"
            type="text"
            maxlength="64"
            :placeholder="t('device.group.name_placeholder')"
            autocomplete="off"
          />
          <button class="primary" type="submit" :disabled="!newGroupName.trim()">
            {{ t("common.create") }}
          </button>
          <button type="button" @click="cancelCreateGroup">{{ t("common.cancel") }}</button>
        </form>
      </div>
    </template>

    <div v-else class="empty-state">
      <span class="empty-icon">
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <rect x="3" y="4" width="18" height="6" rx="1.6" />
          <rect x="3" y="14" width="18" height="6" rx="1.6" />
          <path d="M7 7h.01M7 17h.01" />
        </svg>
      </span>
      <h2>{{ t("device.empty_title") }}</h2>
      <p>{{ t("device.empty_hint") }}</p>
      <button class="primary" type="button" @click="emit('create')">
        {{ t("device.create") }}
      </button>
    </div>
  </section>
</template>
