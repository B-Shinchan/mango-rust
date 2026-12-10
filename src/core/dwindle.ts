import type { LayoutConfig, Point, Rect } from './types';

const MIN_SPLIT_RATIO = 0.05;
const MAX_SPLIT_RATIO = 0.95;
const MIN_MANUAL_RATIO = 0.001;
const MAX_MANUAL_RATIO = 0.999;

export type SplitDirectionMode = 'toggle' | 'horizontal' | 'vertical';

interface DwindleLeaf {
  kind: 'leaf';
  clientId: number;
  customLeafSplitH: boolean;
}

interface DwindleSplit {
  kind: 'split';
  nodeId: number;
  splitH: boolean;
  splitLocked: boolean;
  customLeafSplitH: boolean;
  ratio: number;
  container: Rect;
  first: DwindleNode;
  second: DwindleNode;
}

type DwindleNode = DwindleLeaf | DwindleSplit;

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function emptyRect(): Rect {
  return { x: 0, y: 0, w: 0, h: 0 };
}

function newLeaf(clientId: number, customLeafSplitH: boolean): DwindleLeaf {
  return { kind: 'leaf', clientId, customLeafSplitH };
}

function nodeContains(node: DwindleNode, clientId: number): boolean {
  if (node.kind === 'leaf') return node.clientId === clientId;
  return nodeContains(node.first, clientId) || nodeContains(node.second, clientId);
}

function firstLeafId(node: DwindleNode): number {
  let cur: DwindleNode = node;
  while (cur.kind === 'split') {
    cur = cur.first;
  }
  return cur.clientId;
}

function collectLeafIds(node: DwindleNode, out: number[]): void {
  if (node.kind === 'leaf') {
    out.push(node.clientId);
  } else {
    collectLeafIds(node.first, out);
    collectLeafIds(node.second, out);
  }
}

function findLeafPath(node: DwindleNode, clientId: number, path: boolean[]): boolean {
  if (node.kind === 'leaf') {
    return node.clientId === clientId;
  }
  path.push(true);
  if (findLeafPath(node.first, clientId, path)) return true;
  path.pop();
  path.push(false);
  if (findLeafPath(node.second, clientId, path)) return true;
  path.pop();
  return false;
}

function countBlockItems(node: DwindleNode, splitH: boolean): number {
  if (node.kind === 'split' && node.splitH === splitH) {
    return countBlockItems(node.first, splitH) + countBlockItems(node.second, splitH);
  }
  return 1;
}

function nodeAt(root: DwindleNode, path: boolean[]): DwindleNode | null {
  let cur: DwindleNode = root;
  for (const goFirst of path) {
    if (cur.kind !== 'split') return null;
    cur = goFirst ? cur.first : cur.second;
  }
  return cur;
}

function splitAt(root: DwindleNode, path: boolean[]): DwindleSplit | null {
  const n = nodeAt(root, path);
  return n && n.kind === 'split' ? n : null;
}

function leafAt(root: DwindleNode, path: boolean[]): DwindleLeaf | null {
  const n = nodeAt(root, path);
  return n && n.kind === 'leaf' ? n : null;
}

function replaceAtPath(
  root: DwindleNode,
  path: boolean[],
  transform: (node: DwindleNode) => DwindleNode,
): DwindleNode {
  if (path.length === 0) {
    return transform(root);
  }
  if (root.kind !== 'split') return root;
  const [goFirst, ...rest] = path;
  if (goFirst) {
    root.first = replaceAtPath(root.first, rest, transform);
  } else {
    root.second = replaceAtPath(root.second, rest, transform);
  }
  return root;
}

function collectBlockChain(
  root: DwindleNode,
  leafPath: boolean[],
  splitH: boolean,
): { chain: boolean[][]; ratios: number[] } {
  const chain: boolean[][] = [leafPath.slice()];
  for (let depth = leafPath.length - 1; depth >= 0; depth -= 1) {
    const ancestor = leafPath.slice(0, depth);
    const s = splitAt(root, ancestor);
    if (s && s.splitH === splitH) {
      chain.push(ancestor);
    } else {
      break;
    }
  }
  const ratios = new Array<number>(chain.length).fill(1.0);
  for (let i = chain.length - 1; i >= 1; i -= 1) {
    const sPath = chain[i];
    const childWentFirst = leafPath[sPath.length];
    const s = splitAt(root, sPath);
    const splitRatio = s ? s.ratio : 0.5;
    ratios[i - 1] = childWentFirst ? ratios[i] * splitRatio : ratios[i] * (1.0 - splitRatio);
  }
  return { chain, ratios };
}

function splitAxis(origin: number, span: number, gap: number, ratio: number): [number, number, number, number] {
  const g = Math.max(0, gap);
  if (span >= g + 2) {
    const rawFirst = Math.trunc(span * ratio) - Math.trunc(g / 2);
    const firstSpan = clamp(rawFirst, 1, span - g - 1);
    const secondOrigin = origin + firstSpan + g;
    const secondSpan = span - firstSpan - g;
    return [origin, firstSpan, secondOrigin, secondSpan];
  }
  if (span >= 2) {
    const firstSpan = clamp(Math.round(span * ratio), 1, span - 1);
    const secondOrigin = origin + firstSpan;
    const secondSpan = span - firstSpan;
    return [origin, firstSpan, secondOrigin, secondSpan];
  }
  const clamped = Math.max(1, span);
  return [origin, clamped, origin, clamped];
}

function splitBox(area: Rect, splitH: boolean, ratio: number, gapH: number, gapV: number): [Rect, Rect] {
  if (splitH) {
    const [x1, w1, x2, w2] = splitAxis(area.x, area.w, gapH, ratio);
    return [
      { x: x1, y: area.y, w: w1, h: area.h },
      { x: x2, y: area.y, w: w2, h: area.h },
    ];
  }
  const [y1, h1, y2, h2] = splitAxis(area.y, area.h, gapV, ratio);
  return [
    { x: area.x, y: y1, w: area.w, h: h1 },
    { x: area.x, y: y2, w: area.w, h: h2 },
  ];
}

function assignNode(
  node: DwindleNode,
  area: Rect,
  gapH: number,
  gapV: number,
  out: Array<[number, Rect]>,
): void {
  if (node.kind === 'leaf') {
    out.push([
      node.clientId,
      { x: area.x, y: area.y, w: Math.max(1, area.w), h: Math.max(1, area.h) },
    ]);
    return;
  }
  if (!node.splitLocked && node.container.w === 0 && node.container.h === 0) {
    node.splitH = area.w >= area.h;
  }
  node.container = { ...area };
  const [firstArea, secondArea] = splitBox(area, node.splitH, node.ratio, gapH, gapV);
  assignNode(node.first, firstArea, gapH, gapV, out);
  assignNode(node.second, secondArea, gapH, gapV, out);
}

function cloneNode(node: DwindleNode): DwindleNode {
  if (node.kind === 'leaf') {
    return { ...node };
  }
  return {
    ...node,
    container: { ...node.container },
    first: cloneNode(node.first),
    second: cloneNode(node.second),
  };
}

export class DwindleTree {
  private root: DwindleNode | null = null;
  private nextNodeId = 0;

  clone(): DwindleTree {
    const copy = new DwindleTree();
    copy.root = this.root ? cloneNode(this.root) : null;
    copy.nextNodeId = this.nextNodeId;
    return copy;
  }

  isEmpty(): boolean {
    return this.root === null;
  }

  contains(clientId: number): boolean {
    return this.root !== null && nodeContains(this.root, clientId);
  }

  firstLeafId(): number | null {
    return this.root ? firstLeafId(this.root) : null;
  }

  rootSplitInfo(): { splitH: boolean; splitLocked: boolean; ratio: number } | null {
    if (!this.root || this.root.kind !== 'split') return null;
    return {
      splitH: this.root.splitH,
      splitLocked: this.root.splitLocked,
      ratio: this.root.ratio,
    };
  }

  leafCustomSplitH(clientId: number): boolean | null {
    if (!this.root) return null;
    const path: boolean[] = [];
    if (!findLeafPath(this.root, clientId, path)) return null;
    const leaf = leafAt(this.root, path);
    return leaf ? leaf.customLeafSplitH : null;
  }

  syncAndArrange(
    area: Rect,
    gapH: number,
    gapV: number,
    visible: Array<[number, Rect]>,
    focusedId: number | null,
    prevFocusedId: number | null,
    cursor: Point,
    cfg: LayoutConfig,
  ): Array<[number, Rect]> {
    if (visible.length === 0 || area.w <= 0 || area.h <= 0) {
      return [];
    }

    const existingLeaves: number[] = [];
    if (this.root) {
      collectLeafIds(this.root, existingLeaves);
    }
    for (const id of existingLeaves) {
      if (!visible.some(([visId]) => visId === id)) {
        this.remove(id, cfg);
      }
    }

    let focusAnchor: number | null =
      (focusedId !== null && this.contains(focusedId) ? focusedId : null) ??
      (prevFocusedId !== null && this.contains(prevFocusedId) ? prevFocusedId : null) ??
      focusedId ??
      visible[0][0];

    const ratio = cfg.dwindleSplitRatio;
    for (const [visId] of visible) {
      if (!this.contains(visId)) {
        const focusGeom =
          focusAnchor !== null
            ? (visible.find(([id]) => id === focusAnchor)?.[1] ?? emptyRect())
            : emptyRect();
        this.insertWithConfig(visId, focusAnchor, focusGeom, cursor, ratio, cfg);
        if (focusAnchor === null) {
          focusAnchor = visId;
        }
      }
    }

    return this.assign(area, gapH, gapV);
  }

  assign(area: Rect, gapH: number, gapV: number): Array<[number, Rect]> {
    if (!this.root || area.w <= 0 || area.h <= 0) return [];
    const out: Array<[number, Rect]> = [];
    assignNode(this.root, area, gapH, gapV, out);
    return out;
  }

  insertWithConfig(
    newId: number,
    focusedId: number | null,
    focusedGeom: Rect,
    cursor: Point,
    defaultRatio: number,
    cfg: LayoutConfig,
  ): void {
    if (this.contains(newId)) return;
    if (!this.root) {
      this.root = newLeaf(newId, true);
      return;
    }

    const targetId =
      focusedId !== null && this.contains(focusedId)
        ? focusedId
        : (this.firstLeafId() ?? newId);

    const fg =
      focusedGeom.w > 0 && focusedGeom.h > 0
        ? focusedGeom
        : (this.leafParentContainer(targetId) ?? focusedGeom);

    const fcx = fg.x + fg.w * 0.5;
    const fcy = fg.y + fg.h * 0.5;

    let splitH: boolean;
    let asFirst: boolean;
    let lock: boolean;

    if (cfg.dwindleSmartSplit) {
      const halfW = fg.w * 0.5;
      const halfH = fg.h * 0.5;
      const nx = Math.abs(halfW) > Number.EPSILON ? (cursor.x - fcx) / halfW : 0;
      const ny = Math.abs(halfH) > Number.EPSILON ? (cursor.y - fcy) / halfH : 0;
      if (Math.abs(ny) > Math.abs(nx)) {
        splitH = false;
        asFirst = ny < 0;
        lock = true;
      } else {
        splitH = true;
        asFirst = nx < 0;
        lock = true;
      }
    } else {
      const likelyH = fg.w >= fg.h;
      const first = likelyH
        ? cfg.dwindleHorizontalSplit === 0
          ? cursor.x < fcx
          : cfg.dwindleHorizontalSplit === 2
        : cfg.dwindleVerticalSplit === 0
          ? cursor.y < fcy
          : cfg.dwindleVerticalSplit === 2;
      splitH = likelyH;
      asFirst = first;
      lock = false;
    }

    let ratio = defaultRatio;
    const targetPath: boolean[] = [];
    findLeafPath(this.root, targetId, targetPath);

    if (cfg.dwindleManualSplit) {
      const targetNode = nodeAt(this.root, targetPath);
      splitH = targetNode ? targetNode.customLeafSplitH : true;
      lock = true;
      asFirst = false;

      const { chain, ratios } = collectBlockChain(this.root, targetPath, splitH);
      const nOld =
        chain.length > 1
          ? (() => {
              const blockRoot = nodeAt(this.root!, chain[chain.length - 1]);
              return blockRoot ? countBlockItems(blockRoot, splitH) : 1;
            })()
          : 1;
      const n = nOld + 1;
      const pTargetOld = ratios[0];
      const pSplitNew = (pTargetOld * (n - 1)) / n + 1 / n;
      const denom = Math.max(pSplitNew, 1e-5);
      ratio = clamp(
        asFirst ? (1 / n) / denom : ((pTargetOld * (n - 1)) / n) / denom,
        MIN_MANUAL_RATIO,
        MAX_MANUAL_RATIO,
      );
    }

    this.insert(newId, targetId, ratio, asFirst, splitH, lock, cfg.dwindleManualSplit);
  }

  insert(
    newId: number,
    focusedId: number | null,
    ratio: number,
    asFirst: boolean,
    splitH: boolean,
    lock: boolean,
    manualSplit: boolean,
  ): void {
    if (this.contains(newId)) return;
    if (!this.root) {
      this.root = newLeaf(newId, true);
      return;
    }

    let root = this.root;
    const targetId =
      focusedId !== null && nodeContains(root, focusedId) ? focusedId : firstLeafId(root);
    const targetPath: boolean[] = [];
    findLeafPath(root, targetId, targetPath);

    if (manualSplit) {
      const { chain, ratios } = collectBlockChain(root, targetPath, splitH);
      const nOld =
        chain.length > 1
          ? (() => {
              const blockRoot = nodeAt(root, chain[chain.length - 1]);
              return blockRoot ? countBlockItems(blockRoot, splitH) : 1;
            })()
          : 1;
      const n = nOld + 1;
      for (let i = chain.length - 1; i >= 1; i -= 1) {
        const pS = ratios[i];
        const sPath = chain[i];
        const childWentFirst = targetPath[sPath.length];
        const split = splitAt(root, sPath);
        if (split) {
          const pFirst = pS * split.ratio;
          const pSNew = Math.max((pS * (n - 1)) / n + 1 / n, 1e-5);
          const pFirstNew = childWentFirst
            ? (pFirst * (n - 1)) / n + 1 / n
            : (pFirst * (n - 1)) / n;
          split.ratio = clamp(pFirstNew / pSNew, MIN_MANUAL_RATIO, MAX_MANUAL_RATIO);
        }
      }
    }

    this.nextNodeId += 1;
    const nodeId = this.nextNodeId;
    root = replaceAtPath(root, targetPath, (targetNode) => {
      const inheritCustom = targetNode.customLeafSplitH;
      const leaf = newLeaf(newId, inheritCustom);
      const [first, second] = asFirst ? [leaf, targetNode] : [targetNode, leaf];
      return {
        kind: 'split',
        nodeId,
        splitH,
        splitLocked: lock,
        customLeafSplitH: inheritCustom,
        ratio,
        container: emptyRect(),
        first,
        second,
      };
    });
    this.root = root;
  }

  remove(clientId: number, cfg: LayoutConfig): boolean {
    if (!this.root) return false;
    let root = this.root;
    const leafPath: boolean[] = [];
    if (!findLeafPath(root, clientId, leafPath)) {
      return false;
    }
    if (leafPath.length === 0) {
      this.root = null;
      return true;
    }

    const leafIsFirst = leafPath[leafPath.length - 1];
    const parentPath = leafPath.slice(0, leafPath.length - 1);
    const parentSplit = splitAt(root, parentPath);
    const parentSplitH = parentSplit ? parentSplit.splitH : true;

    if (cfg.dwindleManualSplit) {
      const { chain, ratios } = collectBlockChain(root, leafPath, parentSplitH);
      if (chain.length > 2) {
        const pDel = Math.min(ratios[0], 0.999);
        for (let i = chain.length - 1; i >= 2; i -= 1) {
          const sPath = chain[i];
          const pS = ratios[i];
          const childWentFirst = leafPath[sPath.length];
          const split = splitAt(root, sPath);
          if (split) {
            const pFirst = pS * split.ratio;
            const denom = Math.max(pS - pDel, 0.0001);
            split.ratio = clamp(
              childWentFirst ? (pFirst - pDel) / denom : pFirst / denom,
              MIN_MANUAL_RATIO,
              MAX_MANUAL_RATIO,
            );
          }
        }
      }
    }

    root = replaceAtPath(root, parentPath, (parentNode) => {
      if (parentNode.kind !== 'split') return parentNode;
      const sibling = leafIsFirst ? parentNode.second : parentNode.first;
      if (sibling.kind === 'split' && !cfg.dwindlePreserveSplit && !cfg.dwindleSmartSplit) {
        sibling.container = { ...sibling.container, w: 0, h: 0 };
      }
      return sibling;
    });
    this.root = root;
    return true;
  }

  resizeStep(clientId: number, dx: number, dy: number): boolean {
    if (!this.root) return false;
    const leafPath: boolean[] = [];
    if (!findLeafPath(this.root, clientId, leafPath) || leafPath.length === 0) {
      return false;
    }

    let hPath: boolean[] | null = null;
    let vPath: boolean[] | null = null;
    for (let depth = leafPath.length - 1; depth >= 0; depth -= 1) {
      const ancestor = leafPath.slice(0, depth);
      const split = splitAt(this.root, ancestor);
      if (split) {
        if (split.splitH && !hPath) hPath = ancestor;
        else if (!split.splitH && !vPath) vPath = ancestor;
        if (hPath && vPath) break;
      }
    }
    if (!hPath && !vPath) return false;

    let changed = false;
    if (hPath && dx !== 0) {
      const split = splitAt(this.root, hPath);
      if (split) {
        const cw = Math.max(1, split.container.w);
        split.ratio = clamp(split.ratio + dx / cw, MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
        changed = true;
      }
    }
    if (vPath && dy !== 0) {
      const split = splitAt(this.root, vPath);
      if (split) {
        const ch = Math.max(1, split.container.h);
        split.ratio = clamp(split.ratio + dy / ch, MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
        changed = true;
      }
    }
    return changed;
  }

  setSplitDirection(clientId: number, mode: SplitDirectionMode): boolean {
    if (!this.root) return false;
    const path: boolean[] = [];
    if (!findLeafPath(this.root, clientId, path)) return false;
    const leaf = leafAt(this.root, path);
    if (!leaf) return false;
    if (mode === 'toggle') leaf.customLeafSplitH = !leaf.customLeafSplitH;
    else if (mode === 'horizontal') leaf.customLeafSplitH = true;
    else leaf.customLeafSplitH = false;
    return true;
  }

  toggleCurrentSplit(clientId: number): boolean {
    if (!this.root) return false;
    const path: boolean[] = [];
    if (!findLeafPath(this.root, clientId, path) || path.length === 0) return false;
    const parent = splitAt(this.root, path.slice(0, path.length - 1));
    if (!parent) return false;
    parent.splitH = !parent.splitH;
    parent.splitLocked = true;
    return true;
  }

  private leafParentContainer(clientId: number): Rect | null {
    if (!this.root) return null;
    const path: boolean[] = [];
    if (!findLeafPath(this.root, clientId, path) || path.length === 0) return null;
    const parent = splitAt(this.root, path.slice(0, path.length - 1));
    return parent ? parent.container : null;
  }
}
