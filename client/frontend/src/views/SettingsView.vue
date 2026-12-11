<script setup lang="ts">
import { computed, onUnmounted, reactive, ref, watch } from "vue";
import { resetConfig, saveSettings, useClient } from "../client";
import PageHead from "../components/PageHead.vue";
import { clockTime, errorMessage, lastErrorOf } from "../format";

const { snapshot } = useClient();

const DEFAULT_SERVER_URL = "http://127.0.0.1:8080";

const form = reactive({ serverUrl: "", hostname: "" });
const message = reactive({ text: "", kind: "" as "" | "ok" | "error" });
const saving = ref(false);
const copied = ref(false);
const copyError = ref("");

// 表单只回填一次：之后由用户输入驱动，每秒一次的轮询不会覆盖正在输入的内容。
let filled = false;

function fill(next: { serverUrl: string; hostname: string } | null): void {
  if (!next) return;
  form.serverUrl = next.serverUrl || DEFAULT_SERVER_URL;
  form.hostname = next.hostname;
}

watch(
  snapshot,
  (current) => {
    if (!current || filled) return;
    fill({ serverUrl: current.serverUrl, hostname: current.hostnameSet });
    filled = true;
  },
  { immediate: true },
);

// ---- 状态区 ----

// 结论互斥：读取中 / 没配置 / 正在连 / 连上了 / 控制面拒绝 / 本机错误 / 连接异常。
type Phase =
  "loading" | "unconfigured" | "connecting" | "online" | "rejected" | "degraded" | "error";

// 控制面拒绝没有独立字段，原因落在 lastError 里（例如 401 unauthorized）。
// 本机故障（配置读不出来、core 起不来）也写 lastError，但状态多半已经是 error；
// 所以只有状态不是 error、或错误原文本身就指向认证时，才判成「控制面拒绝」。
const AUTH_ERROR = /401|403|unauthorized|forbidden|不认这把钥匙/i;

const phase = computed<Phase>(() => {
  const current = snapshot.value;
  if (!current) return "loading";
  if (current.status === "unconfigured" || !current.status) return "unconfigured";
  if (current.status === "online") return "online";
  if (current.lastError) {
    const localFault = current.status === "error" && !AUTH_ERROR.test(current.lastError);
    return localFault ? "error" : "rejected";
  }
  if (current.status === "error") return "error";
  if (current.status === "connecting") return "connecting";
  return "degraded";
});

const PHASE_TITLE: Record<Phase, string> = {
  loading: "正在读取状态",
  unconfigured: "未配置",
  connecting: "正在连接",
  online: "已连接",
  rejected: "被控制面拒绝",
  degraded: "连接异常",
  error: "本机错误",
};

const title = computed(() => PHASE_TITLE[phase.value]);

const detail = computed(() => {
  switch (phase.value) {
    case "loading":
      return "正在读取客户端状态…";
    case "unconfigured":
      return "本机尚未配置。先在控制面「新建设备」中登记下方公钥，再填写地址并保存。";
    case "connecting":
      return "配置已保存，正在向控制面发送心跳。";
    case "online":
      return "控制面已接受本机公钥，心跳正常。";
    case "rejected":
      return "控制面拒绝了本机身份，连接未建立。";
    case "degraded":
      return "连接尚未建立：控制面或 core 尚未就绪，下一轮轮询会重试。";
    case "error":
      return "本机出错，连接未建立。";
  }
  return "";
});

// lastError 由轮询刷新：用户什么都没做，拒绝原因也会自己出现或消失。
const lastError = computed(() => lastErrorOf(snapshot.value));
const showError = computed(
  () =>
    lastError.value !== "" &&
    (phase.value === "rejected" || phase.value === "error" || phase.value === "degraded"),
);

const errorLabel = computed(() => {
  if (phase.value === "rejected") return "控制面返回";
  if (phase.value === "error") return "本机错误";
  return "最近错误";
});

const pubkey = computed(() => snapshot.value?.pubkey ?? "");

// 状态灯：与全局状态位同一套四档色，只按本页的结论档位取色。
const stateLamp = computed(() => {
  if (phase.value === "online") return "full";
  if (phase.value === "connecting") return "pending";
  if (phase.value === "degraded") return "half";
  if (phase.value === "rejected" || phase.value === "error") return "none";
  return "";
});

const serverHost = computed(() => (snapshot.value?.serverUrl ?? "").replace(/^https?:\/\//, ""));

// 开机自启注册的是安装根的启动器（mesh / mesh.exe），不是 core：
// 这一行回答的是「登录时会拉起哪个程序」。
const launcherPath = computed(() => snapshot.value?.launcherPath ?? "");

const meta = computed(() => {
  const current = snapshot.value;
  if (!current) return "";
  // 结论与心跳挂在同一行：卡片标题说明「这是连接」，右侧说明「此刻怎么样」。
  const parts: string[] = [title.value];
  if (phase.value === "online") parts.push("最近心跳 " + clockTime(current.lastHeartbeat));
  if (serverHost.value) parts.push(serverHost.value);
  return parts.join(" · ");
});

// 公钥不是秘密：抄进控制台、发给自己都行，所以复制失败也只需要提示手动选中。
async function onCopyPubkey(): Promise<void> {
  if (!pubkey.value) return;
  copyError.value = "";
  try {
    await navigator.clipboard.writeText(pubkey.value);
    copied.value = true;
    window.setTimeout(() => (copied.value = false), 1500);
  } catch {
    copyError.value = "复制失败：浏览器拒绝了剪贴板访问，请手动选中公钥。";
  }
}

// 开机自启没有开关：启动时注册、从托盘退出时注销，这里只如实报告此刻的状态。
const autostartState = computed(() => {
  const current = snapshot.value;
  if (!current) return "";
  if (current.autostartError) return "未生效：" + current.autostartError;
  return current.autostartEnabled ? "已注册" : "未注册";
});

// 保存成功只代表本地配置写好了：最多挂几秒说明「正在连接」，之后由状态区接着讲。
let okTimer = 0;

function note(text: string, kind: "" | "ok" | "error"): void {
  window.clearTimeout(okTimer);
  message.kind = kind;
  message.text = text;
  if (kind === "ok") {
    okTimer = window.setTimeout(() => {
      message.kind = "";
      message.text = "";
    }, 5000);
  }
}

onUnmounted(() => window.clearTimeout(okTimer));

async function onSave(): Promise<void> {
  saving.value = true;
  note("", "");
  try {
    const next = await saveSettings({
      serverUrl: form.serverUrl,
      hostname: form.hostname,
    });
    fill({ serverUrl: next.serverUrl, hostname: next.hostnameSet });
    note("已保存，正在连接…", "ok");
  } catch (err) {
    // 只有本机写盘失败才走到这里；控制面拒绝会出现在上面状态区的 lastError 里。
    note("保存失败：" + errorMessage(err), "error");
  } finally {
    saving.value = false;
  }
}

// 删除本地配置可逆的部分只有「重新填一次地址」：公私钥与服务端槽位都不动。
const resetting = ref(false);
const resetNote = reactive({ text: "", kind: "" as "" | "ok" | "error" });

async function onReset(): Promise<void> {
  const ok = window.confirm(
    "删除本地配置？\n\n" +
      "断开连接并清除本机配置，回到初次配置状态。设备密钥与日志保留，重新填写地址并保存即可再连。",
  );
  if (!ok) return;
  resetting.value = true;
  resetNote.kind = "";
  resetNote.text = "";
  try {
    await resetConfig();
    note("", "");
    // 删完就回到首次配置的输入状态：地址回到默认值，设备名清空。
    filled = false;
    fill({ serverUrl: "", hostname: "" });
    resetNote.kind = "ok";
    resetNote.text = "本地配置已删除。";
  } catch (err) {
    resetNote.kind = "error";
    resetNote.text = "删除失败：" + errorMessage(err);
  } finally {
    resetting.value = false;
  }
}
</script>
<template>
  <div class="view">
    <div class="page">
      <PageHead title="设置" sub="本机的连接参数与系统集成。" />

      <form @submit.prevent="onSave">
        <!-- 状态与连接参数是一件事的两面：连没连上、拿什么去连，合成一张卡。 -->
        <section class="section state" :class="phase">
          <header>
            <i class="lamp" :class="stateLamp" />
            <span>连接</span>
            <span v-if="meta" class="state-meta" :title="snapshot?.serverUrl || ''">{{
              meta
            }}</span>
          </header>
          <div class="form-body">
            <p class="state-detail">{{ detail }}</p>
            <div v-if="showError" class="notice error error-box">
              <div class="error-line">
                <span class="error-label">{{ errorLabel }}</span>
                <code class="error-text">{{ lastError }}</code>
              </div>
            </div>
            <p v-if="showError && phase === 'rejected'" class="hint">
              401
              表示控制面不认这把公钥：在控制面「新建设备」中填入它；已绑定到其它槽位时，用「换钥匙」改为这把。
            </p>
            <p v-else-if="showError && phase === 'error'" class="hint">
              本机故障，与公钥无关。修复后下一轮轮询自动恢复。
            </p>
            <!-- 公钥与控制面地址是同一件事的两步：先在控制面登记公钥，再填地址保存。 -->
            <div class="pubkey">
              <div class="pubkey-head">
                <span class="pubkey-label">本机公钥</span>
                <button
                  class="btn quiet end"
                  type="button"
                  :disabled="!pubkey"
                  @click="onCopyPubkey"
                >
                  {{ copied ? "已复制" : "复制" }}
                </button>
              </div>
              <code class="pubkey-value" :title="pubkey">{{ pubkey || "暂未生成" }}</code>
              <p v-if="!pubkey" class="hint">密钥尚未生成，稍后再复制。</p>
              <p v-if="copyError" class="msg error">{{ copyError }}</p>
            </div>
            <div class="field">
              <label for="serverUrl">控制面地址</label>
              <input
                id="serverUrl"
                v-model="form.serverUrl"
                type="text"
                placeholder="https://mesh.example.com"
                autocomplete="off"
                spellcheck="false"
              />
            </div>
            <div class="field">
              <label for="hostname">设备名</label>
              <input
                id="hostname"
                v-model="form.hostname"
                type="text"
                placeholder="留空使用本机主机名"
                autocomplete="off"
              />
              <span class="hint">设置本机在 Mesh 网络中的显示名称。</span>
            </div>
            <div class="form-foot">
              <span class="msg" :class="message.kind" role="status">{{ message.text }}</span>
              <button type="submit" class="btn primary" :disabled="saving">
                {{ saving ? "保存中…" : "保存并连接" }}
              </button>
            </div>
          </div>
        </section>
      </form>

      <section class="section">
        <header>开机自启</header>
        <div class="form-body">
          <template v-if="snapshot?.autostartSupported">
            <dl class="kv">
              <div>
                <dt>当前</dt>
                <dd>{{ autostartState }}</dd>
              </div>
              <div>
                <dt>启动器</dt>
                <dd :title="launcherPath">{{ launcherPath || "—" }}</dd>
              </div>
            </dl>
            <p class="hint">已写入任务计划程序，在登录时触发；应用启动时添加，手动退出时移除。</p>
          </template>
          <p v-else class="hint">开机自启由服务管理器负责，客户端不参与。</p>
        </div>
      </section>

      <!-- 破坏性操作隔一条线再往下放，和「保存」保持足够距离，不并排成等权重卡片。 -->
      <section class="section danger">
        <header>删除本地配置</header>
        <div class="form-body">
          <p class="hint">断开连接并删除本机配置，回到初次配置状态。</p>
          <dl class="kv">
            <div>
              <dt>删除</dt>
              <dd>本机配置</dd>
            </div>
            <div>
              <dt>保留</dt>
              <dd>设备密钥、日志</dd>
            </div>
          </dl>
          <div class="form-foot">
            <span class="msg" :class="resetNote.kind">{{ resetNote.text }}</span>
            <button class="btn danger" type="button" :disabled="resetting" @click="onReset">
              {{ resetting ? "删除中…" : "删除本地配置" }}
            </button>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>
<style scoped>
.view {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
}
.page {
  max-width: 720px;
  margin: 0 auto;
  padding: var(--s5) var(--s5) var(--s6);
  display: flex;
  flex-direction: column;
  gap: var(--s3);
}

/* 连接卡：卡头是「连接 + 此刻结论」，卡内是公钥、地址、设备名与保存。 */
.state > header .lamp {
  margin-right: 2px;
}
.state.online > header .lamp {
  background: var(--lamp-full);
}
.state.degraded > header .lamp {
  background: var(--lamp-half);
}
.state.rejected > header .lamp,
.state.error > header .lamp {
  background: var(--lamp-none);
}

/* 心跳与地址是状态的补充；窗口窄时让位给标题，别把标题挤成两行。 */
.state-meta {
  margin-left: auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--muted);
  font-size: var(--fs-xs);
  font-weight: 400;
  font-variant-numeric: tabular-nums;
}
.state-detail {
  margin: 0;
  color: var(--muted);
  font-size: var(--fs-sm);
  line-height: 1.6;
}

/* 拒绝原因原样贴出来：这是用户唯一能看到 401 的地方，不能截断。 */
.error-box {
  display: block;
}
.error-line {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}
.error-label {
  font-size: var(--fs-xs);
  color: var(--danger);
}
.error-text {
  font-family: var(--mono);
  font-size: var(--fs-xs);
  line-height: 1.6;
  color: var(--danger);
  white-space: pre-wrap;
  word-break: break-word;
  user-select: all;
}

/* 公钥块：等宽、可整段选中；长串按字符换行，不撑破卡片。 */
.pubkey {
  padding: var(--s2) var(--s3);
  border: 1px solid var(--line);
  border-radius: var(--r2);
  background: var(--wash);
}
.pubkey-head {
  display: flex;
  align-items: center;
  gap: var(--s2);
}
.pubkey-label {
  color: var(--muted);
  font-size: var(--fs-xs);
}
.pubkey-head .end {
  margin-left: auto;
}
.pubkey-value {
  display: block;
  margin-top: var(--s1);
  font-family: var(--mono);
  font-size: var(--fs-xs);
  line-height: 1.6;
  color: var(--ink);
  word-break: break-all;
  user-select: all;
}

.form-body {
  display: flex;
  flex-direction: column;
  gap: var(--s3);
  padding: var(--s3);
}
.field {
  display: grid;
  gap: 5px;
}
.field label {
  color: var(--muted);
  font-size: var(--fs-sm);
}
.hint {
  display: block;
  margin: 0;
  color: var(--faint);
  font-size: var(--fs-xs);
  line-height: 1.6;
}

input[type="text"] {
  width: 100%;
  height: 32px;
  padding: 0 10px;
  border: 1px solid var(--line);
  border-radius: var(--r2);
  background: var(--card);
  color: var(--ink);
  font: inherit;
  font-size: var(--fs-sm);
  outline: none;
}
input[type="text"]:focus {
  border-color: var(--accent);
}
input::placeholder {
  color: var(--faint);
}

/* 保存属于「连接」这张卡：按钮和反馈贴在卡片底部，和下面的系统设置分开。 */
.form-foot {
  display: flex;
  align-items: center;
  gap: var(--s3);
  margin-top: var(--s1);
  padding-top: var(--s3);
  border-top: 1px solid var(--hair);
}
.msg {
  min-width: 0;
  overflow-wrap: anywhere;
  font-size: var(--fs-sm);
  color: var(--muted);
}
.msg.ok {
  color: var(--ok);
}
.msg.error {
  color: var(--danger);
}
.form-foot .btn {
  margin-left: auto;
  flex: none;
}

/* 破坏性操作单独一片区域：红边 + 红色按钮，与「保存」拉开距离。 */
.section.danger {
  border-color: rgba(180, 35, 24, 0.28);
}
.section.danger > header {
  color: var(--danger);
}

@media (max-width: 520px) {
  .state-meta {
    margin-left: 0;
    width: 100%;
  }
  .form-foot {
    flex-wrap: wrap;
  }
}
</style>
