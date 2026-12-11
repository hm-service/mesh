import { ref } from "vue";

import enUsRaw from "../i18n/en-us.lang?raw";
import zhCnRaw from "../i18n/zh-cn.lang?raw";

/** 界面语言：两份清单的键相同，值分别是中文与英文。 */
export type Language = "zh-cn" | "en-us";

/** 语言选择的存储键：localStorage 有值时优先于浏览器语言。 */
const LANGUAGE_KEY = "ui.lang";

/** t 的参数：数组按 {0}/{1} 取，对象按 {name} 取。 */
export type TranslateArgs = Record<string, string | number> | readonly (string | number)[];

/** CATALOGS 在模块加载时解析一次：清单是 JSON，用 ?raw 读入后自己解析。 */
const CATALOGS: Record<Language, Readonly<Record<string, string>>> = {
  "zh-cn": JSON.parse(zhCnRaw) as Record<string, string>,
  "en-us": JSON.parse(enUsRaw) as Record<string, string>,
};

/** detectLanguage 按 localStorage → navigator.language 的顺序判定，默认中文。 */
function detectLanguage(): Language {
  // 没有 window（测试、构建期）就没有用户语言：固定中文，结果才可复现。
  if (typeof window === "undefined") return "zh-cn";
  try {
    const stored = window.localStorage.getItem(LANGUAGE_KEY);
    if (stored === "zh-cn" || stored === "en-us") return stored;
  } catch {
    // 隐私模式下读取 localStorage 可能抛错：退回浏览器语言。
  }
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-cn" : "en-us";
}

/** language 是当前界面语言；t 读取它，切换后所有模板里的 t 调用会重新求值。 */
export const language = ref<Language>(detectLanguage());

/**
 * t 按 key 取当前语言的文案，并把 {0}/{name} 占位符换成 args 里的值。
 * 找不到 key 时原样返回 key：缺条目会在界面上直接暴露出来。
 */
export function t(key: string, args?: TranslateArgs): string {
  const text = CATALOGS[language.value][key];
  if (text === undefined) return key;
  if (args === undefined) return text;
  return text.replace(/\{(\w+)\}/g, (placeholder, name: string) => {
    const value = Array.isArray(args)
      ? (args as readonly (string | number)[])[Number(name)]
      : (args as Record<string, string | number>)[name];
    return value === undefined ? placeholder : String(value);
  });
}

/** setLanguage 切换语言并记住选择；存不下（隐私模式）时只对本次会话生效。 */
export function setLanguage(next: Language): void {
  language.value = next;
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(LANGUAGE_KEY, next);
  } catch {
    // 存储不可用时不做补救：下次打开按浏览器语言判定。
  }
}

/** locale 返回给 Intl / toLocaleString 用的语言标签（与清单名不同）。 */
export function locale(): string {
  return language.value === "zh-cn" ? "zh-CN" : "en-US";
}
