import { describe, expect, it } from "vitest";
import {
  connectionDotClass,
  connectionHint,
  connectionState,
  connectionText,
  coreText,
  identityText,
  meshDotClass,
  meshText,
} from "./format";
import type { DeviceSummary } from "./api";

function device(status: string, reachable?: boolean): DeviceSummary {
  return { status, runtime: reachable === undefined ? undefined : { reachable } } as DeviceSummary;
}

describe("connectionState", () => {
  it("心跳与 VPN 都通才算完全连通", () => {
    expect(connectionState(device("online", true))).toBe("full");
    expect(connectionText("full")).toBe("完全连通");
    expect(connectionDotClass("full")).toBe("lamp full");
  });

  it("core 明确说没连上才是部分连通", () => {
    expect(connectionState(device("online", false))).toBe("partial");
    expect(connectionText("partial")).toBe("部分连通");
    expect(connectionDotClass("partial")).toBe("lamp none");
  });

  it("查不到 core 是「不知道」，与不通分开", () => {
    expect(connectionState(device("online"))).toBe("uncertain");
    expect(connectionText("uncertain")).toBe("连通未知");
    expect(connectionDotClass("uncertain")).toBe("lamp half");
  });

  it("只报了 core 在跑、没报 reachable 的老客户端也算不知道", () => {
    const legacy = { status: "online", runtime: { coreRunning: true } } as DeviceSummary;
    expect(connectionState(legacy)).toBe("uncertain");
  });

  it("心跳不在就是离线，不看最后一次观测", () => {
    expect(connectionState(device("offline", true))).toBe("offline");
    expect(connectionText("offline")).toBe("离线");
    expect(connectionDotClass("offline")).toBe("lamp");
  });
});

describe("connectionHint", () => {
  it("在线时讲清 VPN 是哪一半", () => {
    expect(connectionHint(device("online", true), "3 秒前")).toBe("控制平面：在线\nVPN：通");
    expect(connectionHint(device("online", false), "3 秒前")).toBe("控制平面：在线\nVPN：不通");
    expect(connectionHint(device("online"), "3 秒前")).toBe(
      "控制平面：在线\nVPN：不知道（core 没起来，或那一刻查不到它）",
    );
  });

  it("离线时给出最后心跳，并说明观测已过期", () => {
    expect(connectionHint(device("offline", true), "2 分钟前")).toBe(
      "控制平面：离线（最后心跳 2 分钟前）\nVPN：未知（最后观测已过期）",
    );
  });
});

describe("meshText", () => {
  it("离线设备不显示最后一次心跳的观测值", () => {
    expect(meshText(device("offline", true))).toBe("mesh 未知");
    expect(meshDotClass(device("offline", true))).toBe("lamp");
    expect(coreText(device("offline", true))).toBe("未知");
  });

  it("在线设备按 core 报的连通状态区分通与不通", () => {
    expect(meshText(device("online", true))).toBe("mesh 通");
    expect(meshText(device("online", false))).toBe("mesh 不通");
    expect(meshText(device("online"))).toBe("mesh 未知");
  });
});

describe("identityText", () => {
  it("正式节点与凭据节点各自有文案", () => {
    expect(identityText("formal")).toBe("正式节点");
    expect(identityText("credential")).toBe("凭据节点");
  });

  it("空串表示配置解析失败，不能显示成凭据节点", () => {
    expect(identityText("")).toBe("配置无法解析");
  });
});
