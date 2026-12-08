import { expect, test } from "./fixtures";

// 四页各自的关键骨架：夹具里都有对应内容，能不能渲染出来是面板自己的事。

test("网络页：指标行与节点列表", async ({ page }) => {
  await page.goto("/admin/network");
  await expect(page.getByRole("heading", { name: "网络" })).toBeVisible();

  // 指标行四格：在线节点 / 直连 / 中继 / 平均延迟。
  await expect(page.getByText("在线节点", { exact: true })).toBeVisible();
  await expect(page.getByText("平均延迟", { exact: true })).toBeVisible();
  await expect(page.getByText(/\d+ ms$/).first()).toBeVisible();

  // 节点列表：本机行、直连节点与中继节点都在。
  await expect(page.getByRole("heading", { name: "节点" })).toBeVisible();
  await expect(page.getByText("mini-pc", { exact: true })).toBeVisible();
  await expect(page.getByText("晴空的主电脑", { exact: true })).toBeVisible();
  await expect(page.getByText("本机", { exact: true }).first()).toBeVisible();

  // 页头只留两个动作：刷新与主按钮「复制地址」。设置走侧栏，不在页头重复入口。
  const actions = page.locator(".page-actions button");
  await expect(actions).toHaveCount(2);
  await expect(actions.nth(0)).toHaveText("刷新");
  await expect(actions.nth(1)).toHaveText("复制地址");
  await expect(actions.nth(1)).toHaveClass(/\bprimary\b/);
});

test("服务页：结论行与清单", async ({ page }) => {
  await page.goto("/admin/service");
  await expect(page.getByRole("heading", { name: "服务" })).toBeVisible();

  // 结论行：两项 online，一句话说完。
  await expect(page.getByText("全部 2 项正常", { exact: true })).toBeVisible();
  await expect(page.getByText(/最近一轮/)).toBeVisible();

  // 清单：分组带与两条服务行。
  await expect(page.getByText("游戏", { exact: true })).toBeVisible();
  await expect(page.getByText("Minecraft", { exact: true })).toBeVisible();
  await expect(page.getByText("10.126.126.11:25565", { exact: true })).toBeVisible();
});

test("日志页：列表与来源筛选", async ({ page }) => {
  await page.goto("/admin/log");

  // 日志行：应用事件与内核输出各一条，合并的重复行带条数。
  await expect(page.getByText("面板已就绪", { exact: true }).first()).toBeVisible();
  await expect(page.getByText("listeners 已就绪", { exact: true }).first()).toBeVisible();

  // 工具栏的来源分段与底部计数是日志页的骨架。
  await expect(page.getByRole("button", { name: /全部/ })).toBeVisible();
  await expect(page.getByText(/共 3 行/)).toBeVisible();
});

test("运行信息页：四段只读信息", async ({ page }) => {
  await page.goto("/admin/runtime");
  await expect(page.getByRole("heading", { name: "运行信息" })).toBeVisible();

  // 网络与身份两段补自原右栏，内核、配置与客户端由原「运行」一段拆出。
  await expect(page.getByText("内网 IP", { exact: true })).toBeVisible();
  await expect(page.getByText("设备名", { exact: true })).toBeVisible();
  await expect(page.getByText("认证方式", { exact: true })).toBeVisible();
  await expect(page.getByText("core 版本", { exact: true })).toBeVisible();
  await expect(page.getByText("最近心跳", { exact: true })).toBeVisible();
  await expect(page.getByText("配置 hash", { exact: true })).toBeVisible();
  await expect(page.getByText("面板地址", { exact: true })).toBeVisible();
});

test("设置页：表单与保存动作", async ({ page }) => {
  await page.goto("/admin/config");
  await expect(page.getByRole("heading", { name: "设置" })).toBeVisible();

  await expect(page.getByLabel("控制面地址")).toHaveValue("https://mesh.example.com");
  await expect(page.getByLabel("设备名")).toHaveValue("laptop");
  await expect(page.getByText("本机公钥", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "保存并连接" })).toBeVisible();
});
