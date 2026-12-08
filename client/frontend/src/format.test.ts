import { describe, expect, it } from "vitest";
import {
  latencyClass,
  latencyRangeText,
  latencyText,
  linkState,
  linkText,
  faultOf,
  faultText,
  overallState,
  overallText,
  sortNodes,
} from "./format";
import type { NodeRow } from "./api/types";

function row(overrides: Partial<NodeRow> = {}): NodeRow {
  return {
    ip: "10.0.0.1",
    hostname: "node",
    pathKind: "direct",
    path: [],
    pathIncomplete: false,
    hops: 1,
    tunnels: ["udp"],
    natType: "PortRestricted",
    latencyMs: 20,
    version: "2.7.1-abcdef",
    proxyCidrs: [],
    ...overrides,
  };
}

function names(list: NodeRow[]): string[] {
  return list.map((node) => node.hostname);
}

describe("linkState", () => {
  it("单个平面只分通与不通，没有结论的一档不说成不通", () => {
    expect(linkText(true)).toBe("通");
    expect(linkText(false)).toBe("不通");
    expect(linkText(undefined)).toBe("待定");
  });

  it("样式名与文案取自同一次判定", () => {
    expect(linkState(true)).toBe("online");
    expect(linkState(false)).toBe("offline");
    expect(linkState(undefined)).toBe("connecting");
  });
});

describe("overallState", () => {
  it("两个平面的组合穷尽成四档，文案与灯色都跟档走", () => {
    expect(overallState(true, true)).toBe("full");
    expect(overallState(true, false)).toBe("control");
    expect(overallState(false, true)).toBe("vpn");
    expect(overallState(false, false)).toBe("none");
    expect(overallText("full")).toBe("已连接");
    expect(overallText("control")).toBe("主控已连接");
    expect(overallText("vpn")).toBe("仅节点可达");
    expect(overallText("none")).toBe("离线");
  });

  it("明确的结论优先：一面确实通就按它说", () => {
    expect(overallState(true, undefined)).toBe("control");
    expect(overallState(undefined, true)).toBe("vpn");
  });

  it("两平面都不通时，引擎的 status 补出「没配置 / 本机错误」这类原因", () => {
    expect(faultOf("unconfigured", false, false)).toBe("unconfigured");
    expect(faultOf("error", false, false)).toBe("error");
    expect(faultOf("degraded", false, undefined)).toBe("degraded");
    expect(faultText("unconfigured")).toBe("未配置");
    expect(faultText("error")).toBe("本机错误");
  });

  it("任一平面确实通就不算故障，status 不该盖掉已连接", () => {
    expect(faultOf("error", true, false)).toBe("");
    expect(faultOf("unconfigured", false, true)).toBe("");
    expect(faultOf("online", false, false)).toBe("");
  });
  it("两面都没有结论、或只有不通的一面有结论时才停在对不上号的那一档", () => {
    expect(overallState(undefined, undefined)).toBe("pending");
    expect(overallState(false, undefined)).toBe("pending");
    expect(overallState(false, false)).toBe("none");
    expect(overallText("pending")).toBe("连接中");
  });
});

describe("latencyText", () => {
  it("一律一位小数，不出现浮点尾巴", () => {
    expect(latencyText(11)).toBe("11.0 ms");
    expect(latencyText(11.04)).toBe("11.0 ms");
    expect(latencyText(6.877000000000001)).toBe("6.9 ms");
    expect(latencyText(27.607)).toBe("27.6 ms");
  });

  it("未知仍然是破折号", () => {
    expect(latencyText(null)).toBe("—");
    expect(latencyText(undefined)).toBe("—");
    expect(latencyText(Number.NaN)).toBe("—");
    expect(latencyText(Number.POSITIVE_INFINITY)).toBe("—");
  });
});

describe("latencyRangeText", () => {
  it("区间只写一次单位", () => {
    expect(latencyRangeText(6.877000000000001, 27.607)).toBe("6.9 – 27.6 ms");
  });

  it("两端相同时只写一个数", () => {
    expect(latencyRangeText(11, 11)).toBe("11.0 ms");
  });
});

describe("latencyClass", () => {
  it("按 <50 / 50–100 / ≥100 分档", () => {
    expect(latencyClass(0)).toBe("fast");
    expect(latencyClass(49.9)).toBe("fast");
    expect(latencyClass(50)).toBe("medium");
    expect(latencyClass(99.9)).toBe("medium");
    expect(latencyClass(100)).toBe("slow");
    expect(latencyClass(5000)).toBe("slow");
  });

  it("未知不进任何一档", () => {
    expect(latencyClass(null)).toBe("unknown");
    expect(latencyClass(undefined)).toBe("unknown");
    expect(latencyClass(Number.NaN)).toBe("unknown");
  });
});

describe("节点表排序", () => {
  it("节点名按自然序，数字段按数值比", () => {
    const list = [
      row({ ip: "10.0.0.10", hostname: "node10" }),
      row({ ip: "10.0.0.2", hostname: "node2" }),
      row({ ip: "10.0.0.3", hostname: "laptop" }),
    ];
    expect(names(sortNodes(list, "name", "asc"))).toEqual(["laptop", "node2", "node10"]);
    expect(names(sortNodes(list, "name", "desc"))).toEqual(["node10", "node2", "laptop"]);
  });

  it("地址按 IPv4 数值比", () => {
    const list = [
      row({ ip: "10.126.126.10" }),
      row({ ip: "10.126.126.9" }),
      row({ ip: "10.126.126.2" }),
    ];
    expect(sortNodes(list, "ip", "asc").map((node) => node.ip)).toEqual([
      "10.126.126.2",
      "10.126.126.9",
      "10.126.126.10",
    ]);
    // 不是合法 IPv4 的行退回文本比较，不参与数值序。
    expect(
      sortNodes([row({ ip: "not-an-ip" }), row({ ip: "10.0.0.2" })], "ip", "asc").map(
        (node) => node.ip,
      ),
    ).toEqual(["10.0.0.2", "not-an-ip"]);
  });

  it("路径按 直达 < 中继 < 未知 的稳定秩", () => {
    const list = [
      row({ ip: "10.0.0.1", hostname: "relay", pathKind: "relay" }),
      row({ ip: "10.0.0.2", hostname: "unknown", pathKind: "weird" }),
      row({ ip: "10.0.0.3", hostname: "direct", pathKind: "direct" }),
    ];
    expect(names(sortNodes(list, "route", "asc"))).toEqual(["direct", "relay", "unknown"]);
    expect(names(sortNodes(list, "route", "desc"))).toEqual(["unknown", "relay", "direct"]);
  });

  it("版本按数值段比，不按字符串", () => {
    const list = [
      row({ ip: "10.0.0.1", hostname: "a", version: "2.10.0-bbb" }),
      row({ ip: "10.0.0.2", hostname: "b", version: "2.7.1-aaa" }),
      row({ ip: "10.0.0.3", hostname: "c", version: "2.9.9-ccc" }),
    ];
    expect(names(sortNodes(list, "version", "asc"))).toEqual(["b", "c", "a"]);
  });

  it("延迟未知的行正序倒序都排在最后", () => {
    const list = [
      row({ ip: "10.0.0.1", hostname: "unknown", latencyMs: null }),
      row({ ip: "10.0.0.2", hostname: "slow", latencyMs: 140 }),
      row({ ip: "10.0.0.3", hostname: "fast", latencyMs: 10 }),
    ];
    expect(names(sortNodes(list, "latency", "asc"))).toEqual(["fast", "slow", "unknown"]);
    expect(names(sortNodes(list, "latency", "desc"))).toEqual(["slow", "fast", "unknown"]);
  });

  it("同值行保持 core 给的相对顺序", () => {
    const list = [
      row({ ip: "10.0.0.1", hostname: "first", latencyMs: 10 }),
      row({ ip: "10.0.0.2", hostname: "second", latencyMs: 10 }),
      row({ ip: "10.0.0.3", hostname: "third", latencyMs: 10 }),
    ];
    expect(names(sortNodes(list, "latency", "asc"))).toEqual(["first", "second", "third"]);
  });
});
