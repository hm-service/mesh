// 审查探针：统计两端 CSS 的令牌引用数与类名引用数，找出无消费者的规则/令牌。
// 用法：node code-reviews/<dir>/scripts/audit-tidiness.mjs client-frontend | server-frontend
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, extname } from "node:path";

const root = process.cwd();
const targets = {
  "client-frontend": { src: "client/frontend/src", css: ["client/frontend/src/styles/tokens.css", "client/frontend/src/styles/base.css"] },
  "server-frontend": { src: "server/frontend/src", css: ["server/frontend/src/styles/tokens.css", "server/frontend/src/styles/base.css", "server/frontend/src/style.css"] },
};
const which = process.argv[2];
const t = targets[which];
if (!t) { console.error("usage: audit-tidiness.mjs client-frontend|server-frontend"); process.exit(2); }

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if ([".vue", ".ts", ".js", ".css"].includes(extname(p))) out.push(p);
  }
  return out;
}
const files = walk(t.src);
const all = files.map((f) => ({ f, text: readFileSync(f, "utf8") }));
const joined = all.map((x) => x.text).join("\n");

const tokenRe = /--[a-z0-9-]+(?=\s*:)/g;
const tokens = [...new Set(all.filter((x) => x.f.includes("tokens.css")).flatMap((x) => [...x.text.matchAll(tokenRe)].map((m) => m[0])))];
const unusedTokens = tokens.filter((name) => {
  const uses = [...joined.matchAll(new RegExp("var\\(\\s*" + name.replace(/-/g, "\\-") + "\\b", "g"))].length;
  return uses === 0;
});

const classRe = /\.([a-zA-Z][a-zA-Z0-9_-]*)/g;
const classDefs = new Map();
for (const [path, text] of t.css.map((p) => [p, readFileSync(join(root, p), "utf8")])) {
  const css = text.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of css.matchAll(classRe)) {
    if (!classDefs.has(m[1])) classDefs.set(m[1], []);
    classDefs.get(m[1]).push(path.split("/").pop());
  }
}
const unusedClasses = [];
for (const [name] of classDefs) {
  // 在模板 class 字符串、脚本类名拼接、动态三元里都算引用；排除 CSS 文件自身。
  const inSource = all.filter((x) => !t.css.includes(x.f.replace(root + "/", "").replace(/\\/g, "/")));
  const re = new RegExp("(?:^|[\\s\"'`])" + name.replace(/[-]/g, "\\-") + "(?:[\\s\"'`]|$)");
  const used = inSource.some((x) => re.test(x.text));
  if (!used) unusedClasses.push(name);
}
console.log(JSON.stringify({ which, files: files.length, unusedTokens, unusedClasses: unusedClasses.sort() }, null, 2));