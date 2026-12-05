import { describe, expect, it } from "vitest";
import type { NodeRow } from "./api/types";
import { buildTopology } from "./topology";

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

describe("buildTopology", () => {
  it("同一节点既是独立节点又是别人路径的中间跳时只放置一次", () => {
    const independent = row({ ip: "10.0.0.5", hostname: "peer-x", pathKind: "direct", path: [] });
    const relaying = row({
      ip: "10.0.0.6",
      hostname: "peer-b",
      pathKind: "relay",
      path: [
        { ip: "10.0.0.7", hostname: "hop-y" },
        { ip: "10.0.0.5", hostname: "peer-x" },
      ],
    });

    const { placed, parent } = buildTopology([relaying, independent]);

    // 同一个 IP 不能有两个位置：否则 v-for 重复 key，边会指向另一份位置。
    const ips = placed.map((item) => item.node.ip);
    expect(new Set(ips).size).toBe(ips.length);
    expect([...ips].sort()).toEqual(["10.0.0.5", "10.0.0.6", "10.0.0.7"]);

    // 已勾选节点保留自己的位置与父，不被其它节点的路径改写。
    expect(parent.get("10.0.0.5")).toBe("");
    expect(parent.get("10.0.0.6")).toBe("10.0.0.5");
    const x = placed.find((item) => item.node.ip === "10.0.0.5");
    expect(x?.node.row).toBe(independent);
    expect(x?.node.hop).toBe(false);

    // 为补链路造出来的中间跳仍然进图，只是带 hop 标记。
    const hop = placed.find((item) => item.node.ip === "10.0.0.7");
    expect(hop?.node.hop).toBe(true);
    expect(hop?.node.row).toBeNull();
  });
});
