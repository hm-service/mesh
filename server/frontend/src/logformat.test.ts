import { describe, expect, it } from "vitest";
import { filterLogs, parseLogLine } from "./logformat";

const ACCESS = JSON.stringify({
  timestamp: "2026-12-03T01:38:48+08:00",
  level: "INFO",
  msg: "request",
  client_ip: "10.8.0.100",
  method: "GET",
  path: "/api/admin/devices",
  status: 200,
});

describe("parseLogLine", () => {
  it("拆出时间、级别与其余字段", () => {
    const entry = parseLogLine(ACCESS);
    expect(entry.time).toBe("01:38:48");
    expect(entry.level).toBe("INFO");
    expect(entry.text).toContain("request");
    expect(entry.text).toContain("path=/api/admin/devices");
    expect(entry.text).toContain("status=200");
  });

  it("解析失败时按原文显示", () => {
    const entry = parseLogLine("not json");
    expect(entry.text).toBe("not json");
    expect(entry.time).toBe("");
    expect(entry.level).toBe("");
  });

  it("JSON 不是对象同样按原文显示", () => {
    expect(parseLogLine("[1,2]").text).toBe("[1,2]");
  });
});

describe("filterLogs", () => {
  const lines = [
    parseLogLine(ACCESS),
    parseLogLine(
      JSON.stringify({
        timestamp: "2026-12-03T01:39:00+08:00",
        level: "WARN",
        msg: "admin surface disabled",
      }),
    ),
    parseLogLine(
      JSON.stringify({
        timestamp: "2026-12-03T01:39:01+08:00",
        level: "ERROR",
        msg: "heartbeat",
        error: "boom",
      }),
    ),
  ];

  it("按级别从警告以上筛", () => {
    expect(filterLogs(lines, "warn", "").map((e) => e.level)).toEqual(["WARN", "ERROR"]);
  });

  it("按级别只看错误", () => {
    expect(filterLogs(lines, "error", "").map((e) => e.level)).toEqual(["ERROR"]);
  });

  it("关键字匹配字段值", () => {
    expect(filterLogs(lines, "all", "devices")).toHaveLength(1);
    expect(filterLogs(lines, "all", "boom")).toHaveLength(1);
  });
});
