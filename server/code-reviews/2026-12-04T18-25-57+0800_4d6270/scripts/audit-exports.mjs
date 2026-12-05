// 审查探针：找出 src 顶层 .ts 里 export 的符号在「其它文件」中的引用次数，0 次的列为候选死导出。
import { readFileSync, readdirSync } from "node:fs";

const files = readdirSync("frontend/src").filter((n) => n.endsWith(".ts"));
const src = new Map(files.map((n) => [n, readFileSync("frontend/src/" + n, "utf8")]));
const vue = readdirSync("frontend/src/components").filter((n) => n.endsWith(".vue"));
const all = new Map([...src]);
for (const n of vue) all.set("components/" + n, readFileSync("frontend/src/components/" + n, "utf8"));

const candidates = [];
for (const [name, text] of src) {
  if (name.endsWith(".test.ts") || name.endsWith(".d.ts")) continue;
  for (const m of text.matchAll(/^export (?:async )?(?:function|const|class|interface|type|enum) ([A-Za-z0-9_]+)/gm)) {
    const symbol = m[1];
    let used = 0;
    for (const [other, otherText] of all) {
      if (other === name) continue;
      const re = new RegExp("\\b" + symbol + "\\b", "g");
      used += [...otherText.matchAll(re)].length;
    }
    candidates.push({ name, symbol, used });
  }
}
console.log("== 导出符号在其它文件中的引用次数 ==");
for (const c of candidates.sort((a, b) => a.used - b.used)) console.log(c.used + "\t" + c.name + "\t" + c.symbol);
