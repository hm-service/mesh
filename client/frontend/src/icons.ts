// 面板里所有线性图标共用一套画法：24 的框、圆角端点，描边在 1.55–1.9 之间按图形微调
// （品牌标记 1.55、导航图标 1.7、行展开箭头 1.8、排序图标 1.9）。
// 图标是纯装饰，语义一律由旁边的文字承担。
/** 品牌标记：与 install 里的 icon.svg、控制台 favicon 同一张图的 24px 内联版。 */
export const MARK_RECT = { x: 1, y: 1, width: 22, height: 22, rx: 5.2 } as const;
export const MARK_LINK = "M12 6.6 6.2 16.2h11.6z";
export const MARK_PLATE = "#131C2E";
export const MARK_SPARK = "#38BDF8";
export const MARK_NODES = [
  { cx: 12, cy: 6.6, r: 1.95 },
  { cx: 6.2, cy: 16.2, r: 1.95 },
  { cx: 17.8, cy: 16.2, r: 1.95 },
] as const;

export const ARROW_ICON = "m9.5 5.5 7 6.5-7 6.5";
/** 排序方向：升序是短杠在上、降序是短杠在下，箭头在旁。 */
export const ICON_SORT_ASC = "M7 20V5m0 0-3.2 3.2M7 5l3.2 3.2";
export const ICON_SORT_DESC = "M7 4v15m0 0-3.2-3.2M7 19l3.2-3.2";
