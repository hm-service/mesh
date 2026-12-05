// 审查探针：列出 base.css 与 style.css 里重复定义的顶层选择器，判断哪一份实际生效。
import { readFileSync } from "node:fs";

function rules(path) {
  const text = readFileSync(path, "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " "))
    .replace(/@media[^{]*\{/g, "@media{");
  const out = [];
  let depth = 0;
  let current = "";
  let line = 0;
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    for (const ch of lines[i]) {
      if (ch === "{") {
        if (depth === 0) {
          const sel = current.trim();
          if (sel && !sel.startsWith("@")) out.push({ selector: sel, line: i + 1, body: "" });
        }
        depth++;
        current = "";
      } else if (ch === "}") {
        depth = Math.max(0, depth - 1);
        if (depth === 0) current = "";
      } else if (ch === ";") {
        if (depth === 0) current = "";
      } else if (depth > 0) {
        if (out.length) out[out.length - 1].body += ch;
      } else current += ch;
    }
  }
  return out;
}

const base = rules("frontend/src/styles/base.css");
const style = rules("frontend/src/style.css");
const byBase = new Map();
for (const r of base) {
  for (const sel of r.selector.split(",").map((s) => s.trim())) if (!byBase.has(sel)) byBase.set(sel, r);
}
for (const r of style) {
  for (const sel of r.selector.split(",").map((s) => s.trim())) {
    const hit = byBase.get(sel);
    if (hit) console.log("重复: " + sel + "\n  base.css:" + hit.line + "  " + hit.body.trim().replace(/\s+/g, " ").slice(0, 120) + "\n  style.css:" + r.line + "  " + r.body.trim().replace(/\s+/g, " ").slice(0, 120));
  }
}
