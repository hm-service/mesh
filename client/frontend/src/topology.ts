import type { NodeRow } from "./api/types";

// 画布用固定坐标再整体缩放，节点位置与窗口大小无关。
export const W = 960;
export const H = 620;
export const CX = W / 2;
export const CY = H / 2;
export const BOX_W = 148;
export const BOX_H = 52;

// 图里的一个位置：真节点用它自己的数据，中间跳是为画图造出来的占位节点
// （hop=true），它们只负责把链路补完整，不能点开详情、也不参与勾选。
export interface GNode {
  ip: string;
  hostname: string;
  hop: boolean;
  row: NodeRow | null;
}

export interface Placed {
  node: GNode;
  x: number;
  y: number;
  depth: number;
}

export interface Topology {
  /** 每个 IP 至多出现一次：`v-for` 的 key 与边的位置都以它为准。 */
  placed: Placed[];
  /** 子节点 IP → 父节点 IP；直接挂在本机下的父节点是空串。 */
  parent: Map<string, string>;
}

// 按 IP 排序再排布：心跳换一次顺序不能让整张图重排。
function ipKey(ip: string): number {
  const parts = ip.split(".").map(Number);
  if (parts.length !== 4) return 0;
  const [a, b, c, d] = parts as [number, number, number, number];
  if (![a, b, c, d].every(Number.isFinite)) return 0;
  return a * 16777216 + b * 65536 + c * 256 + d;
}

// 每一层一个椭圆环；层数等于中间跳的个数加一。横轴拉长是补偿框比圆宽。
function ringX(depth: number): number {
  return 300 + (depth - 1) * 240;
}
function ringY(depth: number): number {
  return 196 + (depth - 1) * 158;
}

/**
 * 由勾选的节点表算出整张图的位置。
 *
 * 每个 IP 只拥有一个父与一个放置位置：节点表里的节点先按自己的路径落位；
 * 其它节点路径里的中间跳只为补链路，遇到已经落位的节点（无论它本身是勾选
 * 节点，还是更早补进来的 hop）一律复用既有位置，不改写父、不重复加入
 * children。否则同一个 IP 会挂在两个父节点下，被 `place` 放置两次。
 */
export function buildTopology(rows: NodeRow[]): Topology {
  const list = [...rows].sort((a, b) => ipKey(a.ip) - ipKey(b.ip));
  const parent = new Map<string, string>();
  if (!list.length) return { placed: [], parent };

  const nodes = new Map<string, GNode>();
  const picked = new Set<string>();
  const children = new Map<string, string[]>();
  for (const node of list) {
    nodes.set(node.ip, { ip: node.ip, hostname: node.hostname || node.ip, hop: false, row: node });
    picked.add(node.ip);
  }

  const link = (ip: string, owner: string): void => {
    // 已有位置就复用：一个 IP 只能有一个父，别的路径不能把它挪走。
    if (parent.has(ip)) return;
    parent.set(ip, owner);
    const bucket = children.get(owner);
    if (bucket) bucket.push(ip);
    else children.set(owner, [ip]);
  };

  for (const node of list) {
    let owner = "";
    for (const hop of node.path ?? []) {
      if (!nodes.has(hop.ip)) {
        nodes.set(hop.ip, { ip: hop.ip, hostname: hop.hostname || hop.ip, hop: true, row: null });
      }
      // 勾选节点自己的父由它自己的路径决定（本循环稍后走到它）；其它路径
      // 遇到它时只借它的位置，不改写父，也不把它重复挂进 children。
      if (!picked.has(hop.ip)) link(hop.ip, owner);
      owner = hop.ip;
    }
    link(node.ip, owner);
  }

  const weight = new Map<string, number>();
  const weigh = (ip: string): number => {
    const cached = weight.get(ip);
    if (cached !== undefined) return cached;
    let total = 1;
    for (const kid of children.get(ip) ?? []) total += weigh(kid);
    weight.set(ip, total);
    return total;
  };

  const placed: Placed[] = [];
  const place = (owner: string, start: number, end: number, depth: number): void => {
    const kids = children.get(owner) ?? [];
    if (!kids.length) return;
    const total = kids.reduce((sum, kid) => sum + weigh(kid), 0);
    let cursor = start;
    for (const kid of kids) {
      const node = nodes.get(kid);
      if (!node) continue;
      const span = ((end - start) * weigh(kid)) / total;
      // 整棵树的唯一子节点摆在正上方，否则取扇区中心。
      const angle = owner === "" && kids.length === 1 ? -Math.PI / 2 : cursor + span / 2;
      placed.push({
        node,
        depth,
        x: CX + ringX(depth) * Math.cos(angle),
        y: CY + ringY(depth) * Math.sin(angle),
      });
      place(kid, cursor, cursor + span, depth + 1);
      cursor += span;
    }
  };
  place("", -Math.PI / 2, (3 * Math.PI) / 2, 1);
  return { placed, parent };
}
