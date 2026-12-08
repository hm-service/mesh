<script setup lang="ts">
// 页头行：左边标题与副行，右边本页的主次动作。副行与动作都可缺省，
// 缺省时标题仍然与指标行左缘对齐。
defineProps<{ title: string; sub?: string }>();
</script>

<template>
  <div class="page-head">
    <div class="titles">
      <h1 class="page-title">{{ title }}</h1>
      <p v-if="sub" class="page-sub">{{ sub }}</p>
    </div>
    <div v-if="$slots.actions" class="page-actions"><slot name="actions" /></div>
  </div>
</template>

<style scoped>
.titles {
  min-width: 0;
}
.page-sub {
  margin: 2px 0 0;
}
</style>
