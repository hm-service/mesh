// 审查探针：对照 CSS 选择器与源码里实际出现的 class 名 / CSS 变量，列出从未被引用的候选。
// 用法：node code-reviews/2026-12-04T18-25-57+0800_4d6270/scripts/audit-css.mjs [frontend]
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const ROOT = process.argv[2] ?? "frontend";
const files = [];
(function walk(dir) {
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    const st = statSync(full);
    if (st.isDirectory()) {
      if (name !== "node_modules" && name !== "dist") walk(full);
    } else if (/\.(vue|ts|css)$/.test(name)) files.push(full);
  }
})(ROOT);

const usedClasses = new Set();
const usedVars = new Set();
const cssRules = [];

function recordClassString(text) {
  for (const token of text.split(/\s+/)) if (/^[A-Za-z_][\w-]*$/.test(token)) usedClasses.add(token);
}

for (const file of files) {
  const src = readFileSync(file, "utf8");
  if (file.endsWith(".css") || (file.endsWith(".vue") && /<style/.test(src))) {
    const blocks = [];
    if (file.endsWith(".css")) blocks.push({ text: src, offset: 0 });
    else {
      const re = /<style[^>]*>([\s\S]*?)<\/style>/g;
      let m;
      while ((m = re.exec(src))) {
        const before = src.slice(0, m.index + m[0].indexOf(m[1]));
        blocks.push({ text: m[1], offset: before.split("\n").length - 1 });
      }
    }
    for (const block of blocks) {
      const stripped = block.text.replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " "));
      let depth = 0;
      let current = "";
      const lines = stripped.split("\n");
      for (let i = 0; i < lines.length; i++) {
        for (const ch of lines[i]) {
          if (ch === "{") {
            if (depth === 0) {
              const sel = current.trim();
              if (sel && !sel.startsWith("@")) cssRules.push({ file, line: block.offset + i + 1, selector: sel });
            }
            depth++;
            current = "";
          } else if (ch === "}") {
            depth = Math.max(0, depth - 1);
            if (depth === 0) current = "";
          } else if (ch === ";") {
            if (depth === 0) current = "";
          } else if (depth === 0) current += ch;
        }
      }
    }
  }
  if (file.endsWith(".vue")) {
    const styleAt = src.indexOf("<style");
    const tpl = src.slice(0, styleAt >= 0 ? styleAt : src.length);
    for (const m of tpl.matchAll(/class="([^"]*)"/g)) recordClassString(m[1].replace(/\{\{[\s\S]*?\}\}/g, " "));
    for (const m of tpl.matchAll(/:class="([^"]*)"/g)) {
      for (const q of m[1].matchAll(/"([^"]*)"/g)) recordClassString(q[1]);
      for (const q of m[1].matchAll(/'([^']*)'/g)) recordClassString(q[1]);
    }
  }
  const scriptAt = file.endsWith(".vue") ? src.indexOf("<script") : 0;
  const scriptPart = file.endsWith(".vue") ? src.slice(scriptAt, src.indexOf("<template")) : src;
  for (const m of scriptPart.matchAll(/"([^"\n]*)"|'([^'\n]*)'/g)) recordClassString((m[1] ?? m[2]).replace(/\{[^}]*\}/g, " "));
  for (const m of src.matchAll(/var\(\s*(--[\w-]+)/g)) usedVars.add(m[1]);
}

const tokenDefs = new Map();
for (const file of files) {
  const src = readFileSync(file, "utf8");
  const lines = src.split("\n");
  for (let i = 0; i < lines.length; i++) for (const m of lines[i].matchAll(/(--[\w-]+)\s*:/g)) if (!tokenDefs.has(m[1])) tokenDefs.set(m[1], { file, line: i + 1 });
}

const unusedRules = [];
const seenRule = new Set();
for (const rule of cssRules) {
  const classes = [...rule.selector.matchAll(/\.([A-Za-z_][\w-]*)/g)].map((m) => m[1]);
  const live = classes.filter((c) => usedClasses.has(c));
  if (!classes.length || live.length) continue;
  const key = rule.file + ":" + rule.selector;
  if (seenRule.has(key)) continue;
  seenRule.add(key);
  unusedRules.push(rule);
}
const unusedVars = [...tokenDefs].filter(([name]) => !usedVars.has(name));

console.log("== CSS 里每个 class 都没在源码字符串/模板中出现的选择器 ==");
for (const r of unusedRules) console.log(relative(process.cwd(), r.file) + ":" + r.line + "  " + r.selector);
console.log("");
console.log("== 定义了但没有任何 var() 引用的 CSS 变量 ==");
for (const [name, at] of unusedVars) console.log(relative(process.cwd(), at.file) + ":" + at.line + "  " + name);
console.log("");
console.log("总规则数 " + cssRules.length + "，候选未用规则 " + unusedRules.length + "，变量 " + tokenDefs.size + "，未引用 " + unusedVars.length);
// 附加：CSS 里定义过、但源码任何字符串/模板里都没出现过的 class 名（含复合选择器里的修饰类）。
const cssClasses = new Set();
for (const file of files) {
  const src = readFileSync(file, "utf8");
  const cssPart = file.endsWith(".css") ? src : (src.match(/<style[^>]*>([\s\S]*?)<\/style>/) || [null, ""])[1];
  for (const m of cssPart.replace(/\/\*[\s\S]*?\*\//g, " ").matchAll(/\.([A-Za-z_][\w-]*)/g)) cssClasses.add(m[1]);
}
const unusedClasses = [...cssClasses].filter((c) => !usedClasses.has(c)).sort();
console.log("");
console.log("== CSS 定义过、源码字符串/模板里都没出现的 class ==");
console.log(unusedClasses.join(" "));
