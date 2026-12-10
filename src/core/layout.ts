import { DwindleTree } from './dwindle';
import { statelessScrollArrange } from './scroll';
import { DEFAULT_LAYOUT_CONFIG, type LayoutConfig, type LayoutMeta, type LayoutName, type Rect, type Size } from './types';

export const LAYOUT_LIST: readonly LayoutMeta[] = [
  { index: 0, symbol: 'T', name: 'tile', label: 'Tile', category: 'master' },
  { index: 1, symbol: 'S', name: 'scroller', label: 'Scroller', category: 'scroller' },
  { index: 2, symbol: 'G', name: 'grid', label: 'Grid', category: 'grid' },
  { index: 3, symbol: 'M', name: 'monocle', label: 'Monocle', category: 'stack' },
  { index: 4, symbol: 'D', name: 'deck', label: 'Deck', category: 'stack' },
  { index: 5, symbol: 'CT', name: 'center_tile', label: 'Center Tile', category: 'master' },
  { index: 6, symbol: 'RT', name: 'right_tile', label: 'Right Tile', category: 'master' },
  { index: 7, symbol: 'VS', name: 'vertical_scroller', label: 'V. Scroller', category: 'scroller' },
  { index: 8, symbol: 'VT', name: 'vertical_tile', label: 'V. Tile', category: 'master' },
  { index: 9, symbol: 'VG', name: 'vertical_grid', label: 'V. Grid', category: 'grid' },
  { index: 10, symbol: 'VD', name: 'vertical_deck', label: 'V. Deck', category: 'stack' },
  { index: 11, symbol: 'DW', name: 'dwindle', label: 'Dwindle', category: 'tree' },
  { index: 12, symbol: 'F', name: 'fair', label: 'Fair', category: 'grid' },
  { index: 13, symbol: 'VF', name: 'vertical_fair', label: 'V. Fair', category: 'grid' },
];

export function layoutFromName(name: string): LayoutName | null {
  const found = LAYOUT_LIST.find((l) => l.name === name);
  return found ? found.name : null;
}

export function layoutMeta(name: LayoutName): LayoutMeta {
  return LAYOUT_LIST.find((l) => l.name === name) ?? LAYOUT_LIST[0];
}

export interface EffectiveArea {
  arrangedSize: Size;
  area: Rect;
  innerMain: number;
  innerCross: number;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

export function innerGap(length: number, count: number, maxGap: number): number {
  if (count <= 1) return 0;
  return clamp(Math.trunc((length - count) / (count - 1)), 0, Math.max(0, maxGap));
}

export function computeEffectiveArea(
  size: Size,
  count: number,
  config: LayoutConfig,
  noOuterGap: boolean,
  vertical: boolean,
  verticalTileTrailingGap: boolean,
): EffectiveArea {
  const arrangedSize: Size = vertical ? { w: size.h, h: size.w } : { w: size.w, h: size.h };
  const zeroGaps = config.smartGaps && count === 1;
  let outerH = zeroGaps ? 0 : Math.max(0, config.gapOuterHorizontal);
  let outerV = zeroGaps ? 0 : Math.max(0, config.gapOuterVertical);
  const innerH = zeroGaps ? 0 : Math.max(0, config.gapInnerHorizontal);
  const innerV = zeroGaps ? 0 : Math.max(0, config.gapInnerVertical);

  if (noOuterGap) {
    outerH = 0;
    outerV = 0;
  }

  let outerX: number;
  let outerY: number;
  let trailingY: number;
  let innerMain: number;
  let innerCross: number;

  if (vertical) {
    outerX = Math.min(outerV, Math.trunc((arrangedSize.w - 1) / 2));
    outerY = Math.min(outerH, Math.trunc((arrangedSize.h - 1) / 2));
    trailingY = verticalTileTrailingGap ? Math.min(innerH, outerY) : outerY;
    innerMain = innerV;
    innerCross = innerH;
  } else {
    outerX = Math.min(outerH, Math.trunc((arrangedSize.w - 1) / 2));
    outerY = Math.min(outerV, Math.trunc((arrangedSize.h - 1) / 2));
    trailingY = outerY;
    innerMain = innerH;
    innerCross = innerV;
  }

  const area: Rect = {
    x: outerX,
    y: outerY,
    w: arrangedSize.w - 2 * outerX,
    h: arrangedSize.h - outerY - trailingY,
  };

  return { arrangedSize, area, innerMain, innerCross };
}

function stackRows(area: Rect, rows: number, maxGap: number): Rect[] {
  if (rows <= 0) return [];
  const gap = innerGap(area.h, rows, maxGap);
  let top = area.y;
  let remaining = area.h - gap * (rows - 1);
  const out: Rect[] = [];
  for (let row = 0; row < rows; row += 1) {
    const rowHeight = Math.trunc(remaining / (rows - row));
    out.push({ x: area.x, y: top, w: area.w, h: Math.max(1, rowHeight) });
    top += rowHeight + gap;
    remaining -= rowHeight;
  }
  return out;
}

function tile(
  area: Rect,
  outputWidth: number,
  count: number,
  innerMain: number,
  innerCross: number,
  mfact: number,
  nmaster: number,
): Rect[] {
  const masterNum = Math.min(count, nmaster);
  if (nmaster === 0 || count <= nmaster) {
    return stackRows(area, count, innerCross);
  }

  let mainArea: Rect;
  let stackArea: Rect;
  if (area.w > 1) {
    const gap = Math.min(innerMain, area.w - 2);
    const split = Math.trunc((outputWidth + gap) * Math.fround(mfact));
    const mainW = clamp(split - gap, 1, area.w - gap - 1);
    mainArea = { x: area.x, y: area.y, w: mainW, h: area.h };
    stackArea = { x: area.x + mainW + gap, y: area.y, w: area.w - mainW - gap, h: area.h };
  } else {
    mainArea = area;
    stackArea = area;
  }

  return [
    ...stackRows(mainArea, masterNum, innerCross),
    ...stackRows(stackArea, count - masterNum, innerCross),
  ];
}

function centerTile(
  area: Rect,
  outputWidth: number,
  count: number,
  innerMain: number,
  innerCross: number,
  mfact: number,
  nmaster: number,
): Rect[] {
  if (area.w < 3) {
    return tile(area, outputWidth, count, innerMain, innerCross, mfact, nmaster);
  }

  const gap = innerGap(area.w, 3, innerMain);
  const rawMasterW = Math.trunc((area.w - gap) * Math.fround(mfact));
  const masterW = nmaster === 0 ? 0 : clamp(rawMasterW, 1, Math.max(1, area.w - 2 * gap - 2));
  const sideW = Math.trunc((area.w - masterW) / 2) - gap;
  const masterX = area.x + sideW + gap;
  const master: Rect = { x: masterX, y: area.y, w: masterW, h: area.h };

  const masterNum = Math.min(count, nmaster);
  const tiles = stackRows(master, masterNum, innerCross);
  if (count <= nmaster) return tiles;

  const left: Rect = { x: area.x, y: area.y, w: Math.max(1, sideW), h: area.h };
  const right: Rect = { x: masterX + masterW + gap, y: area.y, w: left.w, h: left.h };

  const [first, second] = count % 2 === 0 ? [right, left] : [left, right];
  const stackCount = count - masterNum;
  const firstRows = stackRows(first, Math.ceil(stackCount / 2), innerCross);
  const secondRows = stackRows(second, Math.trunc(stackCount / 2), innerCross);

  for (let i = 0; i < firstRows.length; i += 1) {
    tiles.push(firstRows[i]);
    if (i < secondRows.length) {
      tiles.push(secondRows[i]);
    }
  }
  return tiles;
}

function deck(
  area: Rect,
  count: number,
  innerMain: number,
  innerCross: number,
  mfact: number,
  nmaster: number,
): Rect[] {
  if (area.w === 1) {
    return Array.from({ length: count }, () => ({ ...area }));
  }
  if (nmaster === 0) {
    const gap = clamp(innerMain, 0, area.w - 1);
    const stack: Rect = { x: area.x + gap, y: area.y, w: area.w - gap, h: area.h };
    return Array.from({ length: count }, () => ({ ...stack }));
  }
  const masterNum = Math.min(count, nmaster);
  if (count <= nmaster) {
    return stackRows(area, masterNum, innerCross);
  }

  const gap = Math.min(innerMain, area.w - 2);
  const masterW = clamp(Math.round(area.w * Math.fround(mfact)), 1, area.w - gap - 1);
  const masterArea: Rect = { x: area.x, y: area.y, w: masterW, h: area.h };
  const stack: Rect = { x: area.x + masterW + gap, y: area.y, w: area.w - masterW - gap, h: area.h };

  const tiles = stackRows(masterArea, masterNum, innerCross);
  for (let i = 0; i < count - masterNum; i += 1) {
    tiles.push({ ...stack });
  }
  return tiles;
}

interface Track {
  start: number;
  length: number;
}

function squareColumns(count: number): number {
  const root = Math.floor(Math.sqrt(count));
  return root + (root * root < count ? 1 : 0);
}

function equalTracks(origin: number, length: number, count: number, maxGap: number): Track[] {
  const gap = innerGap(length, count, maxGap);
  const available = Math.fround(length - (count - 1) * gap);
  const width = Math.fround(available * Math.fround(1.0 / count));
  const end = Math.fround(origin + length);
  let start = Math.fround(origin);
  const tracks: Track[] = [];
  for (let index = 0; index < count; index += 1) {
    const len = index === count - 1 ? Math.fround(end - start) : width;
    tracks.push({ start, length: len });
    start = Math.fround(start + len + gap);
  }
  return tracks;
}

function gridRect(size: Size, column: Track, row: Track): Rect {
  const x = clamp(Math.trunc(column.start), 0, size.w - 1);
  const y = clamp(Math.trunc(row.start), 0, size.h - 1);
  const w = clamp(Math.trunc(column.length), 1, size.w - x);
  const h = clamp(Math.trunc(row.length), 1, size.h - y);
  return { x, y, w, h };
}

function grid(size: Size, area: Rect, count: number, innerMain: number, innerCross: number): Rect[] {
  if (count === 1) {
    const w = Math.max(1, Math.trunc(Math.fround(area.w * Math.fround(0.9))));
    const h = Math.max(1, Math.trunc(Math.fround(area.h * Math.fround(0.9))));
    return [
      gridRect(
        size,
        { start: Math.trunc((size.w - w) / 2), length: w },
        { start: Math.trunc((size.h - h) / 2), length: h },
      ),
    ];
  }
  if (count === 2) {
    const gap = innerGap(area.w, count, innerMain);
    const width = Math.fround((area.w - gap) * 0.5);
    const height = Math.max(1, Math.trunc(area.h * 0.65));
    const row: Track = { start: Math.trunc((size.h - height) / 2) + area.y, length: height };
    return [area.x, Math.fround(area.x + width + gap)].map((start) =>
      gridRect(size, { start, length: width }, row),
    );
  }

  const columnCount = squareColumns(count);
  const rowCount = Math.ceil(count / columnCount);
  const columns = equalTracks(area.x, area.w, columnCount, innerMain);
  const rows = equalTracks(area.y, area.h, rowCount, innerCross);
  const remainder = count % columnCount;

  let shortRow: Track[] = [];
  if (remainder !== 0) {
    const gap = innerGap(area.w, columnCount, innerMain);
    const width = columns[0].length;
    let occupied = 0;
    for (let i = 0; i < remainder; i += 1) {
      occupied = Math.fround(occupied + width);
    }
    occupied = Math.fround(occupied + (remainder - 1) * gap);
    const margin = area.x;
    const offset = Math.fround((size.w - occupied) / 2.0 - margin);
    let start = Math.fround(margin + offset);
    shortRow = [];
    for (let i = 0; i < remainder; i += 1) {
      shortRow.push({ start, length: width });
      start = Math.fround(start + width + gap);
    }
  }

  const tiles: Rect[] = [];
  for (let index = 0; index < rows.length; index += 1) {
    const row = rows[index];
    const cols = index === rowCount - 1 && remainder !== 0 ? shortRow : columns;
    for (const col of cols) {
      tiles.push(gridRect(size, col, row));
    }
  }
  return tiles;
}

function fair(size: Size, area: Rect, count: number, innerMain: number, innerCross: number): Rect[] {
  const columnCount = squareColumns(count);
  const shortCount = Math.trunc(count / columnCount);
  const remainder = count % columnCount;
  const shortColumns = columnCount - remainder;
  const columns = equalTracks(area.x, area.w, columnCount, innerMain);
  const shortRows = shortCount > 0 ? equalTracks(area.y, area.h, shortCount, innerCross) : [];
  const tallRows = remainder === 0 ? [] : equalTracks(area.y, area.h, shortCount + 1, innerCross);

  const tiles: Rect[] = [];
  for (let index = 0; index < columns.length; index += 1) {
    const col = columns[index];
    const rows = index < shortColumns ? shortRows : tallRows;
    for (const row of rows) {
      tiles.push(gridRect(size, col, row));
    }
  }
  return tiles;
}

export function arrangeLayout(
  layout: LayoutName,
  size: Size,
  count: number,
  config: LayoutConfig = DEFAULT_LAYOUT_CONFIG,
): Rect[] {
  if (count === 0 || size.w <= 0 || size.h <= 0) return [];

  if (layout === 'scroller') {
    return statelessScrollArrange('horizontal', size, count, config);
  }
  if (layout === 'vertical_scroller') {
    return statelessScrollArrange('vertical', size, count, config);
  }

  const vertical =
    layout === 'vertical_tile' ||
    layout === 'vertical_grid' ||
    layout === 'vertical_deck' ||
    layout === 'vertical_fair';

  const eff = computeEffectiveArea(
    size,
    count,
    config,
    layout === 'monocle' && config.monocleNoGap,
    vertical,
    layout === 'vertical_tile',
  );
  const mfact = clamp(config.defaultMasterFactor, 0.1, 0.9);
  const nmaster = config.defaultMasterCount;

  let tiles: Rect[];
  switch (layout) {
    case 'monocle':
      tiles = Array.from({ length: count }, () => ({ ...eff.area }));
      break;
    case 'tile':
    case 'right_tile':
    case 'vertical_tile':
      tiles = tile(
        eff.area,
        eff.arrangedSize.w,
        count,
        eff.innerMain,
        eff.innerCross,
        mfact,
        nmaster,
      );
      break;
    case 'center_tile':
      tiles = centerTile(
        eff.area,
        eff.arrangedSize.w,
        count,
        eff.innerMain,
        eff.innerCross,
        mfact,
        nmaster,
      );
      break;
    case 'deck':
    case 'vertical_deck':
      tiles = deck(eff.area, count, eff.innerMain, eff.innerCross, mfact, nmaster);
      break;
    case 'grid':
    case 'vertical_grid':
      tiles = grid(eff.arrangedSize, eff.area, count, eff.innerMain, eff.innerCross);
      break;
    case 'dwindle': {
      const tree = new DwindleTree();
      for (let id = 0; id < count; id += 1) {
        const prevFocus = id > 0 ? id - 1 : null;
        const prevRect =
          prevFocus !== null
            ? (tree
                .assign(eff.area, eff.innerMain, eff.innerCross)
                .find(([cid]) => cid === prevFocus)?.[1] ?? { x: 0, y: 0, w: 0, h: 0 })
            : { x: 0, y: 0, w: 0, h: 0 };
        tree.insertWithConfig(
          id,
          prevFocus,
          prevRect,
          { x: 0, y: 0 },
          config.dwindleSplitRatio,
          config,
        );
      }
      const rects = tree.assign(eff.area, eff.innerMain, eff.innerCross);
      rects.sort((a, b) => a[0] - b[0]);
      tiles = rects.map(([, r]) => r);
      break;
    }
    case 'fair':
    case 'vertical_fair':
      tiles = fair(eff.arrangedSize, eff.area, count, eff.innerMain, eff.innerCross);
      break;
    default:
      tiles = [];
  }

  if (vertical) {
    tiles = tiles.map((r) => ({ x: r.y, y: r.x, w: r.h, h: r.w }));
  } else if (layout === 'right_tile') {
    tiles = tiles.map((r) => ({ ...r, x: size.w - r.x - r.w }));
  }

  return tiles;
}
