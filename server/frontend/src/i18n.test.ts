import { describe, expect, it } from "vitest";
import enUsRaw from "../i18n/en-us.lang?raw";
import zhCnRaw from "../i18n/zh-cn.lang?raw";
import { language, setLanguage, t } from "./i18n";

const zh = JSON.parse(zhCnRaw) as Record<string, string>;
const en = JSON.parse(enUsRaw) as Record<string, string>;

/** placeholders 取出文案里的 {0}/{name} 参数名，用于核对两份清单是否等价。 */
function placeholders(text: string): string[] {
  return [...text.matchAll(/\{(\w+)\}/g)].map((match) => match[1]!).sort();
}

describe("i18n", () => {
  it("默认语言是中文", () => {
    expect(language.value).toBe("zh-cn");
    expect(t("device.title")).toBe("设备");
  });

  it("两份清单的 key 与占位符一致", () => {
    expect(Object.keys(en).sort()).toEqual(Object.keys(zh).sort());
    for (const key of Object.keys(zh)) {
      expect(placeholders(en[key]!), key).toEqual(placeholders(zh[key]!));
    }
  });

  it("缺 key 时原样返回 key", () => {
    expect(t("no.such.key")).toBe("no.such.key");
  });

  it("按数组与对象替换参数", () => {
    expect(t("format.seconds_ago", [5])).toBe("5 秒前");
    expect(t("device.row.open_hint", { name: "laptop" })).toBe("查看 laptop 的详情");
  });

  it("setLanguage 切换语言并作用于 t", () => {
    setLanguage("en-us");
    expect(language.value).toBe("en-us");
    expect(t("device.title")).toBe("Devices");
    setLanguage("zh-cn");
    expect(t("device.title")).toBe("设备");
  });
});
