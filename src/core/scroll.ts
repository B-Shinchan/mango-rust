import type { LayoutConfig, Rect, Size } from './types';

const MIN_PROPORTION = 0.1;
const MAX_PROPORTION = 1.0;
const MIN_STACK_PROPORTION = 0.1;
const MAX_STACK_PROPORTION = 0.9;

export type ScrollOrientation = 'horizontal' | 'vertical';
export type StackDirection = 'left' | 'right' | 'up' | 'down';

export interface TagScrollerDefaults {
  defaultProportion: number;
  defaultProportionSingle: number;
  ignoreProportionSingle: boolean;
}

export function tagScrollerDefaultsFromConfig(cfg: LayoutConfig): TagScrollerDefaults {
  return {
    defaultProportion: cfg.scrollerDefaultProportion,
    defaultProportionSingle: cfg.scrollerDefaultProportionSingle,
    ignoreProportionSingle: cfg.scrollerIgnoreProportionSingle,
  };
}

interface ScrollerMember {
  clientId: number;
  proportion: number;
  proportionSingle: number;
  stackWeight: number;
  stackProportion: number;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function emptyRect(): Rect {
  return { x: 0, y: 0, w: 0, h: 0 };
}

function mainPos(axis: ScrollOrientation, r: Rect): number {
  return axis === 'horizontal' ? r.x : r.y;
}

function mainSpan(axis: ScrollOrientation, r: Rect): number {
  return axis === 'horizontal' ? r.w : r.h;
}

function crossPos(axis: ScrollOrientation, r: Rect): number {
  return axis === 'horizontal' ? r.y : r.x;
}

function crossSpan(axis: ScrollOrientation, r: Rect): number {
  return axis === 'horizontal' ? r.h : r.w;
}

function makeRect(
  axis: ScrollOrientation,
  mPos: number,
  mSpan: number,
  cPos: number,
  cSpan: number,
): Rect {
  return axis === 'horizontal'
    ? { x: mPos, y: cPos, w: mSpan, h: cSpan }
    : { x: cPos, y: mPos, w: cSpan, h: mSpan };
}

function allowsStackDirection(axis: ScrollOrientation, dir: StackDirection): boolean {
  return axis === 'horizontal'
    ? dir === 'left' || dir === 'right'
    : dir === 'up' || dir === 'down';
}

function directionIsBefore(axis: ScrollOrientation, dir: StackDirection): boolean {
  return axis === 'horizontal' ? dir === 'left' : dir === 'up';
}

function axisGaps(
  axis: ScrollOrientation,
  cfg: LayoutConfig,
  smartSingle: boolean,
): [number, number, number, number] {
  const gappih = Math.max(0, cfg.gapInnerHorizontal);
  const gappiv = Math.max(0, cfg.gapInnerVertical);
  const gappoh = Math.max(0, cfg.gapOuterHorizontal);
  const gappov = Math.max(0, cfg.gapOuterVertical);
  if (axis === 'horizontal') {
    return smartSingle ? [0, 0, 0, gappiv] : [gappoh, gappov, gappih, gappiv];
  }
  return smartSingle ? [0, 0, 0, gappih] : [gappov, gappoh, gappiv, gappih];
}

function geomInsideMon(r: Rect, mon: Rect): boolean {
  return (
    r.w > 0 &&
    r.h > 0 &&
    r.x >= mon.x &&
    r.y >= mon.y &&
    r.x + r.w <= mon.x + mon.w &&
    r.y + r.h <= mon.y + mon.h
  );
}

function checkRootInsideMon(
  axis: ScrollOrientation,
  workarea: Rect,
  mon: Rect,
  geom: Rect,
): Rect {
  if (!geomInsideMon(geom, mon)) {
    const centered =
      mainPos(axis, workarea) + Math.trunc((mainSpan(axis, workarea) - mainSpan(axis, geom)) / 2);
    return makeRect(
      axis,
      centered,
      mainSpan(axis, geom),
      crossPos(axis, geom),
      crossSpan(axis, geom),
    );
  }
  return geom;
}

function prevGeomFor(visible: Array<[number, Rect]>, clientId: number): Rect {
  return visible.find(([id]) => id === clientId)?.[1] ?? emptyRect();
}

function arrangeStack(
  axis: ScrollOrientation,
  stack: ScrollerMember[],
  geometry: Rect,
  gapCross: number,
  out: Array<[number, Rect]>,
): void {
  const stackSize = stack.length;
  if (stackSize === 0) return;

  let totalWeight = 0;
  let counted = 0;
  for (const m of stack) {
    if (m.stackWeight > 0) {
      totalWeight += m.stackWeight;
      counted += 1;
    }
  }
  if (totalWeight <= 0) {
    for (const m of stack) {
      m.stackWeight = 1.0;
      totalWeight += 1.0;
    }
  } else if (counted < stackSize) {
    const avg = totalWeight / counted;
    for (const m of stack) {
      if (m.stackWeight <= 0) {
        m.stackWeight = avg;
        totalWeight += avg;
      }
    }
  }
  for (const m of stack) {
    m.stackProportion = m.stackWeight / totalWeight;
  }

  const totalCross = crossSpan(axis, geometry);
  const mPos = mainPos(axis, geometry);
  const mSpan = Math.max(1, mainSpan(axis, geometry));
  let curCross = crossPos(axis, geometry);

  const effGap =
    stackSize > 1 && totalCross >= (stackSize - 1) * gapCross + stackSize ? gapCross : 0;
  let remainCross = Math.max(1, totalCross - (stackSize - 1) * effGap);
  let remainProp = 1.0;

  for (let idx = 0; idx < stackSize; idx += 1) {
    const m = stack[idx];
    const share =
      remainProp > 1e-5 && idx + 1 < stackSize
        ? Math.trunc(remainCross * (m.stackProportion / remainProp))
        : remainCross;
    const itemCross = Math.max(1, share);
    out.push([m.clientId, makeRect(axis, mPos, mSpan, curCross, itemCross)]);
    remainProp -= m.stackProportion;
    remainCross = Math.max(1, remainCross - itemCross);
    curCross += itemCross + effGap;
  }
}

export class ScrollerState {
  stacks: ScrollerMember[][] = [];

  clone(): ScrollerState {
    const copy = new ScrollerState();
    copy.stacks = this.stacks.map((s) => s.map((m) => ({ ...m })));
    return copy;
  }

  isEmpty(): boolean {
    return this.stacks.length === 0;
  }

  stripOrder(): number[] {
    return this.stacks.flatMap((s) => s.map((m) => m.clientId));
  }

  getClientProportion(clientId: number): number | null {
    const loc = this.findMember(clientId);
    if (!loc) return null;
    return this.stacks[loc[0]][0].proportion;
  }

  removeClient(clientId: number): boolean {
    let removed = false;
    for (const stack of this.stacks) {
      const before = stack.length;
      for (let i = stack.length - 1; i >= 0; i -= 1) {
        if (stack[i].clientId === clientId) {
          stack.splice(i, 1);
        }
      }
      if (stack.length !== before) removed = true;
    }
    this.stacks = this.stacks.filter((s) => s.length > 0);
    return removed;
  }

  syncAndArrange(
    axis: ScrollOrientation,
    workarea: Rect,
    monitorBounds: Rect,
    visible: Array<[number, Rect]>,
    focusedId: number | null,
    prevFocusedId: number | null,
    cfg: LayoutConfig,
    tagDefaults: TagScrollerDefaults,
  ): Array<[number, Rect]> {
    if (visible.length === 0 || workarea.w <= 0 || workarea.h <= 0) {
      return [];
    }

    this.pruneToVisible(visible);
    this.insertMissing(visible, focusedId, prevFocusedId, tagDefaults);

    const nHeads = this.stacks.length;
    if (nHeads === 0) return [];

    const workMainOrigin = mainPos(axis, workarea);
    const workMainSpan = mainSpan(axis, workarea);
    const workCrossOrigin = crossPos(axis, workarea);
    const workCrossSpan = crossSpan(axis, workarea);

    const [outerMain, outerCross, gapMain, gapCross] = axisGaps(
      axis,
      cfg,
      cfg.smartGaps && nHeads === 1,
    );
    const effOuterMain = Math.min(outerMain, Math.trunc(Math.max(0, workMainSpan - 1) / 2));
    const effOuterCross = Math.min(outerCross, Math.trunc(Math.max(0, workCrossSpan - 1) / 2));
    const effStructs = Math.min(
      Math.max(0, cfg.scrollerStructs),
      Math.trunc(Math.max(0, workMainSpan - gapMain - 1) / 2),
    );
    const maxClientMain = Math.max(1, workMainSpan - 2 * effStructs - gapMain);

    if (nHeads === 1 && !tagDefaults.ignoreProportionSingle) {
      const head = this.stacks[0][0];
      const singleProp =
        head.proportionSingle > 0 ? head.proportionSingle : tagDefaults.defaultProportionSingle;
      const cSpan = Math.max(1, workCrossSpan - 2 * effOuterCross);
      const mSpan = Math.max(
        1,
        Math.trunc(Math.max(1, workMainSpan - 2 * effOuterMain) * singleProp),
      );
      const mPos = workMainOrigin + Math.trunc((workMainSpan - mSpan) / 2);
      const cPos = workCrossOrigin + Math.trunc((workCrossSpan - cSpan) / 2);
      const target = checkRootInsideMon(
        axis,
        workarea,
        monitorBounds,
        makeRect(axis, mPos, mSpan, cPos, cSpan),
      );
      const out: Array<[number, Rect]> = [];
      arrangeStack(axis, this.stacks[0], target, gapCross, out);
      return out;
    }

    const focusIndex = this.focusStackIndex(focusedId, prevFocusedId) ?? 0;
    const rootId = this.stacks[focusIndex][0].clientId;
    const rootPrevGeom = prevGeomFor(visible, rootId);

    let needScroller = !(
      rootPrevGeom.w > 0 &&
      rootPrevGeom.h > 0 &&
      mainPos(axis, rootPrevGeom) >= workMainOrigin + effStructs &&
      mainPos(axis, rootPrevGeom) + mainSpan(axis, rootPrevGeom) <=
        workMainOrigin + workMainSpan - effStructs
    );

    let needApplyOverspread =
      cfg.scrollerPreferOverspread &&
      nHeads > 1 &&
      (focusIndex === 0 || focusIndex === nHeads - 1) &&
      this.stacks[focusIndex][0].proportion < 1.0;
    const overspreadToStart = focusIndex === 0;

    if (needApplyOverspread) {
      const adjIdx = overspreadToStart ? 1 : focusIndex - 1;
      const adjId = this.stacks[adjIdx][0].clientId;
      const adjGeom = prevGeomFor(visible, adjId);
      const adjInside = geomInsideMon(adjGeom, monitorBounds);
      const sumExceeds =
        this.stacks[adjIdx][0].proportion + this.stacks[focusIndex][0].proportion >= 1.0;
      if (!adjInside || sumExceeds) {
        needScroller = true;
      } else {
        needApplyOverspread = false;
      }
    }

    const focusProp = this.stacks[focusIndex][0].proportion;
    const prevLoc = prevFocusedId !== null ? this.findMember(prevFocusedId) : null;
    const prevProp = prevLoc ? this.stacks[prevLoc[0]][0].proportion : null;
    const preferCenterFits =
      prevProp === null
        ? true
        : prevProp * maxClientMain + focusProp * maxClientMain >
          workMainSpan - 2 * effStructs - gapMain;

    const needApplyCenter =
      cfg.scrollerFocusCenter ||
      nHeads === 1 ||
      (cfg.scrollerPreferCenter && !needApplyOverspread && preferCenterFits);

    if (nHeads === 1 && tagDefaults.ignoreProportionSingle) {
      needScroller = true;
    }

    const focusCrossSpan = Math.max(1, workCrossSpan - 2 * effOuterCross);
    const focusCrossPos = workCrossOrigin + Math.trunc((workCrossSpan - focusCrossSpan) / 2);
    const focusMainSpan = Math.max(1, Math.trunc(maxClientMain * focusProp));
    const tailAlignedPos =
      workMainOrigin + workMainSpan - Math.trunc(focusProp * maxClientMain) - effStructs;

    let focusMainPos: number;
    if (needScroller) {
      if (needApplyCenter) {
        focusMainPos = workMainOrigin + Math.trunc((workMainSpan - focusMainSpan) / 2);
      } else if (needApplyOverspread) {
        focusMainPos = overspreadToStart ? workMainOrigin + effStructs : tailAlignedPos;
      } else if (mainPos(axis, rootPrevGeom) > workMainOrigin + Math.trunc(workMainSpan / 2)) {
        focusMainPos = tailAlignedPos;
      } else {
        focusMainPos = workMainOrigin + effStructs;
      }
    } else {
      focusMainPos = mainPos(axis, rootPrevGeom);
    }

    const focusTarget = checkRootInsideMon(
      axis,
      workarea,
      monitorBounds,
      makeRect(axis, focusMainPos, focusMainSpan, focusCrossPos, focusCrossSpan),
    );

    const stackBoxes: Rect[] = new Array(nHeads);
    stackBoxes[focusIndex] = focusTarget;

    for (let i = 1; i <= focusIndex; i += 1) {
      const idx = focusIndex - i;
      const nextPos = mainPos(axis, stackBoxes[idx + 1]);
      const curMainSpan = Math.max(1, Math.trunc(maxClientMain * this.stacks[idx][0].proportion));
      const curMainPos = nextPos - gapMain - curMainSpan;
      stackBoxes[idx] = makeRect(axis, curMainPos, curMainSpan, focusCrossPos, focusCrossSpan);
    }

    for (let idx = focusIndex + 1; idx < nHeads; idx += 1) {
      const prevBox = stackBoxes[idx - 1];
      const curMainSpan = Math.max(1, Math.trunc(maxClientMain * this.stacks[idx][0].proportion));
      const curMainPos = mainPos(axis, prevBox) + mainSpan(axis, prevBox) + gapMain;
      stackBoxes[idx] = makeRect(axis, curMainPos, curMainSpan, focusCrossPos, focusCrossSpan);
    }

    const out: Array<[number, Rect]> = [];
    for (let i = 0; i < nHeads; i += 1) {
      arrangeStack(axis, this.stacks[i], stackBoxes[i], gapCross, out);
    }
    return out;
  }

  setProportion(clientId: number, proportion: number, ignoreProportionSingle: boolean): boolean {
    if (!Number.isFinite(proportion)) return false;
    if (this.stacks.length <= 1 && !ignoreProportionSingle) return false;
    const loc = this.findMember(clientId);
    if (!loc) return false;
    this.stacks[loc[0]][0].proportion = clamp(proportion, MIN_PROPORTION, MAX_PROPORTION);
    return true;
  }

  switchProportionPreset(
    clientId: number,
    presets: number[],
    ignoreProportionSingle: boolean,
  ): boolean {
    if (presets.length === 0) return false;
    if (this.stacks.length <= 1 && !ignoreProportionSingle) return false;
    const loc = this.findMember(clientId);
    if (!loc) return false;
    const current = this.stacks[loc[0]][0].proportion;
    const idx = presets.findIndex((p) => Math.abs(p - current) < 1e-4);
    const next = idx >= 0 ? presets[(idx + 1) % presets.length] : presets[0];
    this.stacks[loc[0]][0].proportion = clamp(next, MIN_PROPORTION, MAX_PROPORTION);
    return true;
  }

  stackInDirection(clientId: number, axis: ScrollOrientation, dir: StackDirection): boolean {
    if (!allowsStackDirection(axis, dir)) return false;
    const loc = this.findMember(clientId);
    if (!loc) return false;
    const [stackIdx, memberIdx] = loc;
    const before = directionIsBefore(axis, dir);

    if (this.stacks[stackIdx].length > 1) {
      const [member] = this.stacks[stackIdx].splice(memberIdx, 1);
      member.stackWeight = 0;
      member.stackProportion = 1.0;
      const insertIdx = before ? stackIdx : stackIdx + 1;
      this.stacks.splice(insertIdx, 0, [member]);
      return true;
    }

    const targetIdx = before
      ? stackIdx > 0
        ? stackIdx - 1
        : null
      : stackIdx + 1 < this.stacks.length
        ? stackIdx + 1
        : null;
    if (targetIdx === null) return false;

    const [movedStack] = this.stacks.splice(stackIdx, 1);
    const moved = movedStack[0];
    moved.stackWeight = 0;
    const adjustedTarget = targetIdx > stackIdx ? targetIdx - 1 : targetIdx;
    this.stacks[adjustedTarget].push(moved);
    return true;
  }

  resizeStep(
    clientId: number,
    axis: ScrollOrientation,
    clientGeom: Rect,
    dx: number,
    dy: number,
    ignoreProportionSingle: boolean,
  ): boolean {
    const loc = this.findMember(clientId);
    if (!loc) return false;
    const [stackIdx, memberIdx] = loc;
    const [offsetMain, offsetCross, gMain, gCross] =
      axis === 'horizontal'
        ? [dx, dy, clientGeom.w, clientGeom.h]
        : [dy, dx, clientGeom.h, clientGeom.w];

    const geomMain = Math.max(1, gMain);
    const geomCross = Math.max(1, gCross);
    const multiStack = this.stacks.length > 1;
    const stack = this.stacks[stackIdx];
    const oldProp = stack[0].proportion;
    const oldStackProp = stack[memberIdx].stackProportion;
    let changed = false;

    if (offsetMain !== 0 && (multiStack || ignoreProportionSingle)) {
      const deltaMain = (offsetMain * oldProp) / geomMain;
      stack[0].proportion = clamp(oldProp + deltaMain, MIN_PROPORTION, MAX_PROPORTION);
      changed = true;
    }

    if (stack.length > 1 && offsetCross !== 0) {
      let deltaCross = (offsetCross * oldStackProp) / geomCross;
      const isLast = memberIdx + 1 === stack.length;
      if (isLast) deltaCross = -deltaCross;
      const newStackProp = clamp(
        oldStackProp + deltaCross,
        MIN_STACK_PROPORTION,
        MAX_STACK_PROPORTION,
      );
      if (Math.abs(oldStackProp - 1.0) > 1e-4) {
        const scale = (1.0 - newStackProp) / (1.0 - oldStackProp);
        for (let idx = 0; idx < stack.length; idx += 1) {
          if (idx !== memberIdx) {
            stack[idx].stackProportion *= scale;
          }
        }
      }
      stack[memberIdx].stackProportion = newStackProp;
      for (const m of stack) {
        m.stackWeight = m.stackProportion;
      }
      changed = true;
    }
    return changed;
  }

  private pruneToVisible(visible: Array<[number, Rect]>): void {
    for (const stack of this.stacks) {
      for (let i = stack.length - 1; i >= 0; i -= 1) {
        if (!visible.some(([id]) => id === stack[i].clientId)) {
          stack.splice(i, 1);
        }
      }
    }
    this.stacks = this.stacks.filter((s) => s.length > 0);
  }

  private insertMissing(
    visible: Array<[number, Rect]>,
    focusedId: number | null,
    prevFocusedId: number | null,
    defaults: TagScrollerDefaults,
  ): void {
    const newMember = (clientId: number): ScrollerMember => ({
      clientId,
      proportion: defaults.defaultProportion,
      proportionSingle: defaults.defaultProportionSingle,
      stackWeight: 0,
      stackProportion: 1.0,
    });

    if (this.stacks.length === 0) {
      for (const [visId] of visible) {
        this.stacks.push([newMember(visId)]);
      }
      return;
    }

    let anchorIdx: number | null =
      (focusedId !== null ? (this.findMember(focusedId)?.[0] ?? null) : null) ??
      (prevFocusedId !== null ? (this.findMember(prevFocusedId)?.[0] ?? null) : null);

    for (const [visId] of visible) {
      if (this.findMember(visId) !== null) continue;
      const member = [newMember(visId)];
      if (anchorIdx !== null) {
        const insertPos = Math.min(anchorIdx + 1, this.stacks.length);
        this.stacks.splice(insertPos, 0, member);
        anchorIdx = insertPos;
      } else {
        this.stacks.push(member);
      }
    }
  }

  private findMember(clientId: number): [number, number] | null {
    for (let s = 0; s < this.stacks.length; s += 1) {
      for (let m = 0; m < this.stacks[s].length; m += 1) {
        if (this.stacks[s][m].clientId === clientId) return [s, m];
      }
    }
    return null;
  }

  private focusStackIndex(focusedId: number | null, prevFocusedId: number | null): number | null {
    if (focusedId !== null) {
      const loc = this.findMember(focusedId);
      if (loc) return loc[0];
    }
    if (prevFocusedId !== null) {
      const loc = this.findMember(prevFocusedId);
      if (loc) return loc[0];
    }
    return null;
  }
}

export function statelessScrollArrange(
  axis: ScrollOrientation,
  size: Size,
  count: number,
  cfg: LayoutConfig,
): Rect[] {
  if (count === 0 || size.w <= 0 || size.h <= 0) return [];
  const bounds: Rect = { x: 0, y: 0, w: size.w, h: size.h };
  const visible: Array<[number, Rect]> = [];
  for (let id = 0; id < count; id += 1) {
    visible.push([id, emptyRect()]);
  }
  const state = new ScrollerState();
  const rects = state.syncAndArrange(
    axis,
    bounds,
    bounds,
    visible,
    0,
    null,
    cfg,
    tagScrollerDefaultsFromConfig(cfg),
  );
  rects.sort((a, b) => a[0] - b[0]);
  return rects.map(([, r]) => r);
}
