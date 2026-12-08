import { expect, test } from "./fixtures";
import type { Locator, Page } from "@playwright/test";

// 五个板块的标签文案与路径：地址栏、选中态、页面骨架三者必须一起变。
const TABS = [
  { label: "网络", path: "/admin/network" },
  { label: "服务", path: "/admin/service" },
  { label: "日志", path: "/admin/log" },
  { label: "运行信息", path: "/admin/runtime" },
  { label: "设置", path: "/admin/config" },
] as const;

/** 各页的关键骨架：路由对了但内容没渲染出来，同样算失败。 */
function skeleton(page: Page, path: string): Locator {
  switch (path) {
    case "/admin/network":
      return page.getByText("平均延迟", { exact: true });
    case "/admin/service":
      return page.getByText("全部 2 项正常", { exact: true });
    case "/admin/log":
      return page.getByText("面板已就绪", { exact: true });
    case "/admin/runtime":
      return page.getByText("认证方式", { exact: true });
    case "/admin/config":
      return page.getByLabel("控制面地址");
    default:
      throw new Error("未覆盖的板块: " + path);
  }
}

test("根路径落到网络页", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveURL(/\/admin\/network$/);
  await expect(page.getByRole("heading", { name: "网络" })).toBeVisible();
  await expect(page.getByRole("link", { name: "网络" })).toHaveAttribute("aria-current", "page");
});

test("未知路径落到网络页", async ({ page }) => {
  await page.goto("/no-such-page");
  await expect(page).toHaveURL(/\/admin\/network$/);
  await expect(page.getByRole("heading", { name: "网络" })).toBeVisible();
  await expect(page.getByRole("link", { name: "网络" })).toHaveAttribute("aria-current", "page");
});

test("五个标签：地址栏、选中态与页面骨架一致", async ({ page }) => {
  await page.goto("/admin/network");
  for (const tab of TABS) {
    const link = page.getByRole("link", { name: tab.label });
    await link.click();
    await expect(page).toHaveURL(new RegExp(tab.path + "$"));
    await expect(link).toHaveAttribute("aria-current", "page");
    for (const other of TABS) {
      if (other.path === tab.path) continue;
      await expect(page.getByRole("link", { name: other.label })).not.toHaveAttribute(
        "aria-current",
        "page",
      );
    }
    await expect(skeleton(page, tab.path)).toBeVisible();
  }
});

test("后退与前进同时改变地址、选中态与页面", async ({ page }) => {
  await page.goto("/admin/network");
  await page.getByRole("link", { name: "服务" }).click();
  await expect(page).toHaveURL(/\/admin\/service$/);
  await page.getByRole("link", { name: "日志" }).click();
  await expect(page).toHaveURL(/\/admin\/log$/);

  await page.goBack();
  await expect(page).toHaveURL(/\/admin\/service$/);
  await expect(page.getByRole("heading", { name: "服务" })).toBeVisible();
  await expect(page.getByRole("link", { name: "服务" })).toHaveAttribute("aria-current", "page");

  await page.goBack();
  await expect(page).toHaveURL(/\/admin\/network$/);
  await expect(page.getByText("平均延迟", { exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "网络" })).toHaveAttribute("aria-current", "page");

  await page.goForward();
  await expect(page).toHaveURL(/\/admin\/service$/);
  await expect(page.getByText("全部 2 项正常", { exact: true })).toBeVisible();
});

test("直接打开 /admin/service 与 /admin/config 能渲染对应页面", async ({ page }) => {
  await page.goto("/admin/service");
  await expect(page.getByRole("heading", { name: "服务" })).toBeVisible();
  await expect(page.getByText("全部 2 项正常", { exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "服务" })).toHaveAttribute("aria-current", "page");

  await page.goto("/admin/config");
  await expect(page.getByRole("heading", { name: "设置" })).toBeVisible();
  await expect(page.getByLabel("控制面地址")).toHaveValue("https://mesh.example.com");
  await expect(page.getByLabel("设备名")).toHaveValue("laptop");
});

test("深链接打开非网络页，侧栏仍拿到节点数据", async ({ page }) => {
  // 节点表不是网络页专属：首刷必须取一次 dashboard，侧栏的在线数与延迟才不依赖
  // 「首帧路由还没就绪」这种时序巧合（见 client.ts 的 fetchOnce）。
  await page.goto("/admin/runtime");
  await expect(page.getByRole("heading", { name: "运行信息" })).toBeVisible();
  await expect(page.getByText("2 台在线", { exact: false })).toBeVisible();
  await expect(page.getByText("节点数据未知")).toHaveCount(0);
});

test("带 ?token= 打开：令牌进 sessionStorage，地址栏被抹掉", async ({ page }) => {
  await page.goto("/?token=e2e-panel-token");
  await expect(page).toHaveURL(/\/admin\/network$/);

  const url = new URL(page.url());
  expect(url.searchParams.has("token"), "地址栏不应留下 token").toBe(false);
  const stored = await page.evaluate(() => sessionStorage.getItem("mesh-panel-token"));
  expect(stored, "令牌应存进 sessionStorage").toBe("e2e-panel-token");
});
