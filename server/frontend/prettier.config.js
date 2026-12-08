// 前端格式只有 prettier 一处定义：脚本与模板归它，eslint 让出格式类规则。
export default {
  // 面板是宽屏桌面布局，100 列比默认 80 少折很多行。
  printWidth: 100,
  // 检出与 CI 都在 Windows/Linux 之间切，换行符钉死。
  endOfLine: "lf",
};
