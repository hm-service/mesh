<script setup lang="ts">
import BrandMark from "./BrandMark.vue";

// 应用头：品牌 + 本机导航 + 全局状态位。桌面端固定在顶部，桌面上方不再放别的条。
// 右端的插槽留给各页自己的全局动作（这里只有状态位）。
</script>

<template>
  <header class="appbar">
    <div class="brand">
      <BrandMark :size="24" />
      <span class="name">Mesh</span>
    </div>
    <nav class="tabs"><slot name="tabs" /></nav>
    <div class="end"><slot name="end" /></div>
  </header>
</template>

<style scoped>
.appbar{
  flex:none;
  display:flex;
  align-items:center;
  gap:var(--s3);
  height:var(--appbar-desktop);
  padding:0 var(--s5);
  background:var(--card);
  border-bottom:1px solid var(--line);
}
.brand{display:flex;align-items:center;gap:var(--s2);white-space:nowrap}
.name{font-size:var(--fs-md);font-weight:600;letter-spacing:.01em}
.end{margin-left:auto;display:flex;align-items:center;gap:var(--s3)}

/* 导航是一枚分段控件：浅底槽 + 选中项白底轻微投影，和页内其它分段控件同一种东西。 */
.tabs{display:inline-flex;gap:2px;margin-left:var(--s4);padding:3px;border-radius:var(--r2);background:var(--disc)}
.tabs :deep(a){
  display:inline-flex;
  align-items:center;
  height:26px;
  padding:0 var(--s3);
  border:0;
  border-radius:var(--r1);
  background:none;
  color:var(--muted);
  font-size:var(--fs-sm);
  text-decoration:none;
  cursor:pointer;
  transition:background var(--t),color var(--t);
}
.tabs :deep(a:hover){color:var(--ink)}
.tabs :deep(a.router-link-active){
  background:var(--card);
  color:var(--ink);
  font-weight:600;
  box-shadow:0 1px 2px rgba(16,24,40,.08);
}
</style>
