import { ref } from "vue";

/**
 * 遮罩的关闭判定：按下与松开都要落在遮罩本身。
 *
 * 只判 `click.self` 不够：点击事件的 target 是按下与松开两点的公共祖先，
 * 在输入框里选中文字、拖到遮罩上松手时它同样是遮罩，对话框会被误关。
 */
export function useOverlayClose(close: () => void) {
  const pressed = ref(false);
  return {
    onMousedown(event: MouseEvent) {
      pressed.value = event.target === event.currentTarget;
    },
    onClick(event: MouseEvent) {
      if (!pressed.value) return;
      pressed.value = false;
      if (event.target === event.currentTarget) close();
    },
  };
}
