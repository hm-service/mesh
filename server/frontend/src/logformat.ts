/** LogEntry 是控制台日志页的一行：解析失败的原始行也保留，按原文显示。 */
export interface LogEntry {
  /** 服务端返回的原始 JSON 行。 */
  raw: string;
  /** HH:MM:SS；解析失败时为空。 */
  time: string;
  /** INFO / WARN / ERROR；解析失败时为空。 */
  level: string;
  /** msg 与其余字段拼成的一行。 */
  text: string;
}

/**
 * parseLogLine 把服务端的一条 slog JSON 行转成展示用的字段。
 * 时间只取原字符串里的时分秒：浏览器时区不必与服务端的 TZ 相同。
 */
export function parseLogLine(raw: string): LogEntry {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return { raw, time: "", level: "", text: raw };
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return { raw, time: "", level: "", text: raw };
  }
  const record = value as Record<string, unknown>;
  const time = typeof record.timestamp === "string" ? clockOf(record.timestamp) : "";
  const level = typeof record.level === "string" ? record.level.toUpperCase() : "";
  const parts: string[] = [];
  if (typeof record.msg === "string") parts.push(record.msg);
  for (const [key, field] of Object.entries(record)) {
    if (key === "timestamp" || key === "level" || key === "msg") continue;
    parts.push(key + "=" + formatValue(field));
  }
  return { raw, time, level, text: parts.join(" ") };
}

function clockOf(timestamp: string): string {
  const at = timestamp.indexOf("T");
  return at >= 0 ? timestamp.slice(at + 1, at + 9) : timestamp;
}

function formatValue(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** LogLevelFilter 是页面的三档级别过滤。 */
export type LogLevelFilter = "all" | "warn" | "error";

function rank(level: string): number {
  if (level === "ERROR") return 2;
  if (level === "WARN") return 1;
  return 0;
}

/** filterLogs 按级别与关键字筛行；关键字同时匹配展示文本与原始行。 */
export function filterLogs(lines: LogEntry[], min: LogLevelFilter, query: string): LogEntry[] {
  const need = min === "all" ? 0 : min === "warn" ? 1 : 2;
  const needle = query.trim().toLowerCase();
  return lines.filter((entry) => {
    if (rank(entry.level) < need) return false;
    if (!needle) return true;
    return entry.text.toLowerCase().includes(needle) || entry.raw.toLowerCase().includes(needle);
  });
}
