<script setup lang="ts">
import { ref } from "vue";
import BrandMark from "./BrandMark.vue";
import { t } from "../i18n";

const props = defineProps<{ error: string; busy: boolean }>();
const emit = defineEmits<{ submit: [token: string] }>();

const token = ref("");

function onSubmit() {
  if (!token.value || props.busy) return;
  emit("submit", token.value);
}
</script>

<template>
  <main class="login-wrap">
    <form class="login" @submit.prevent="onSubmit">
      <div class="brand">
        <BrandMark :size="22" />
        Mesh <small>{{ t("app.console") }}</small>
      </div>
      <h1>{{ t("login.title") }}</h1>
      <p class="hint">
        {{ t("login.hint_before") }}<code>AUTH_TOKEN</code>{{ t("login.hint_after") }}
      </p>
      <label for="token">{{ t("login.token") }}</label>
      <input id="token" v-model="token" type="password" autocomplete="off" required />
      <div v-if="error" class="err">{{ error }}</div>
      <button class="primary" type="submit" :disabled="busy">
        {{ busy ? t("login.submitting") : t("login.submit") }}
      </button>
    </form>
  </main>
</template>
