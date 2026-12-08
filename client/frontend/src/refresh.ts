import { ref } from "vue";
import { refresh } from "./client";

/**
 * 手动刷新按钮的忙闲状态：一次强制刷新期间禁用按钮，避免连点堆出多个请求。
 * `refresh(true)` 会排在在途请求后面再拉一次，不等下一个轮询 tick。
 */
export function useManualRefresh() {
  const busy = ref(false);
  async function run(): Promise<void> {
    if (busy.value) return;
    busy.value = true;
    try {
      await refresh(true);
    } finally {
      busy.value = false;
    }
  }
  return { busy, run };
}
