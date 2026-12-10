import { DwindleTree, type SplitDirectionMode } from './dwindle';
import { arrangeLayout, computeEffectiveArea } from './layout';
import {
  ScrollerState,
  type ScrollOrientation,
  type StackDirection,
  type TagScrollerDefaults,
  tagScrollerDefaultsFromConfig,
} from './scroll';
import { MAX_TAGS, type TagDirection, TagSet } from './tags';
import {
  type ClientWindow,
  DEFAULT_LAYOUT_CONFIG,
  type LayerSurface,
  type LayoutConfig,
  type LayoutName,
  type Point,
  type Rect,
  type WindowPresentation,
} from './types';

export interface MonitorInfo {
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
  transform: string;
}

export interface TagKey {
  monitor: string;
  tagIndex: number; // 0-based
}

const APP_PRESETS: Array<{
  appid: string;
  title: string;
  accentHue: string;
  previewKind: ClientWindow['previewKind'];
  isXwayland?: boolean;
}> = [
  { appid: 'foot', title: 'foot — cargo test --locked', accentHue: '#E5A424', previewKind: 'terminal' },
  { appid: 'nvim', title: 'nvim — rust/layout/dwindle.rs', accentHue: '#89AA61', previewKind: 'editor' },
  { appid: 'firefox', title: 'Mango Documentation — Layouts', accentHue: '#5E81AC', previewKind: 'browser' },
  { appid: 'btop', title: 'btop — System & Wayland Telemetry', accentHue: '#C87D55', previewKind: 'monitor' },
  { appid: 'yazi', title: 'yazi — ~/src/mango-rust', accentHue: '#A389B8', previewKind: 'files' },
  { appid: 'xterm', title: 'xterm — XWayland Session', accentHue: '#7EA6A6', previewKind: 'terminal', isXwayland: true },
];

export const MANGO_VERSION = '0.1.0-alpha.1';

function tagKey(monitor: string, tagIndex: number): string {
  return `${monitor}:${tagIndex}`;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

export class DesktopEngine {
  config: LayoutConfig;
  monitors: MonitorInfo[];
  activeMonitor: string;
  views: Map<string, TagSet>;
  layouts: Map<string, LayoutName>;
  masterFactors: Map<string, number>;
  masterCounts: Map<string, number>;
  dwindleTrees: Map<string, DwindleTree>;
  scrollerStates: Map<string, ScrollerState>;
  focusedPerMonitor: Map<string, number | null>;
  prevFocusedPerMonitor: Map<string, number | null>;
  clients: ClientWindow[];
  layers: LayerSurface[];
  cursor: Point;
  private nextClientId = 1;
  private nextPresetIndex = 0;

  constructor(config: LayoutConfig = DEFAULT_LAYOUT_CONFIG) {
    this.config = {
      ...config,
      scrollerProportionPreset: [...config.scrollerProportionPreset],
      tagRules: [...config.tagRules],
    };
    this.monitors = [
      {
        name: 'MANGO-NESTED-1',
        x: 0,
        y: 0,
        width: 1280,
        height: 800,
        scale: 1.0,
        transform: 'normal',
      },
      {
        name: 'MANGO-NESTED-2',
        x: 1280,
        y: 0,
        width: 1280,
        height: 800,
        scale: 1.0,
        transform: 'normal',
      },
    ];
    this.activeMonitor = 'MANGO-NESTED-1';
    this.views = new Map();
    this.layouts = new Map();
    this.masterFactors = new Map();
    this.masterCounts = new Map();
    this.dwindleTrees = new Map();
    this.scrollerStates = new Map();
    this.focusedPerMonitor = new Map();
    this.prevFocusedPerMonitor = new Map();
    this.clients = [];
    this.layers = [
      { monitor: 'MANGO-NESTED-1', layer: 'top', name: 'waybar', exclusiveZone: 32 },
      { monitor: 'MANGO-NESTED-1', layer: 'background', name: 'swaybg', exclusiveZone: 0 },
      { monitor: 'MANGO-NESTED-2', layer: 'top', name: 'waybar', exclusiveZone: 32 },
    ];
    this.cursor = { x: 640, y: 400 };

    for (const mon of this.monitors) {
      this.views.set(mon.name, TagSet.FIRST);
      this.focusedPerMonitor.set(mon.name, null);
      this.prevFocusedPerMonitor.set(mon.name, null);
    }

    this.applyTagRulesToState();
  }

  static createDemo(): DesktopEngine {
    const engine = new DesktopEngine(DEFAULT_LAYOUT_CONFIG);
    engine.layouts.set(tagKey('MANGO-NESTED-1', 1), 'dwindle');
    engine.layouts.set(tagKey('MANGO-NESTED-1', 2), 'scroller');
    engine.layouts.set(tagKey('MANGO-NESTED-2', 0), 'center_tile');

    // Seed 3 native Wayland clients on MANGO-NESTED-1 Tag 1
    engine.spawnWindow({ appid: 'foot', title: 'foot — cargo test --locked', monitor: 'MANGO-NESTED-1', tagIndex: 0 });
    engine.spawnWindow({ appid: 'nvim', title: 'nvim — rust/layout.rs', monitor: 'MANGO-NESTED-1', tagIndex: 0 });
    engine.spawnWindow({ appid: 'firefox', title: 'Mango Documentation — Layouts', monitor: 'MANGO-NESTED-1', tagIndex: 0 });

    // Seed 2 clients on Tag 3 (scroller) so switching to Tag 3 immediately showcases scroller
    engine.spawnWindow({ appid: 'btop', title: 'btop — Compositor Telemetry', monitor: 'MANGO-NESTED-1', tagIndex: 2 });
    engine.spawnWindow({ appid: 'yazi', title: 'yazi — ~/mango-rust', monitor: 'MANGO-NESTED-1', tagIndex: 2 });

    // Seed 2 clients on MANGO-NESTED-2 Tag 1
    engine.spawnWindow({ appid: 'foot', title: 'foot — mmsg watch tags', monitor: 'MANGO-NESTED-2', tagIndex: 0 });
    engine.spawnWindow({ appid: 'xterm', title: 'xterm — XWayland Client', monitor: 'MANGO-NESTED-2', tagIndex: 0 });

    engine.activeMonitor = 'MANGO-NESTED-1';
    engine.views.set('MANGO-NESTED-1', TagSet.FIRST);
    engine.focusedPerMonitor.set('MANGO-NESTED-1', 1);
    engine.arrangeAll();
    return engine;
  }

  clone(): DesktopEngine {
    const copy = new DesktopEngine(this.config);
    copy.monitors = this.monitors.map((m) => ({ ...m }));
    copy.activeMonitor = this.activeMonitor;
    copy.views = new Map(this.views);
    copy.layouts = new Map(this.layouts);
    copy.masterFactors = new Map(this.masterFactors);
    copy.masterCounts = new Map(this.masterCounts);
    copy.dwindleTrees = new Map(
      Array.from(this.dwindleTrees.entries()).map(([k, v]) => [k, v.clone()]),
    );
    copy.scrollerStates = new Map(
      Array.from(this.scrollerStates.entries()).map(([k, v]) => [k, v.clone()]),
    );
    copy.focusedPerMonitor = new Map(this.focusedPerMonitor);
    copy.prevFocusedPerMonitor = new Map(this.prevFocusedPerMonitor);
    copy.clients = this.clients.map((c) => ({
      ...c,
      geometry: { ...c.geometry },
      floatingGeometry: { ...c.floatingGeometry },
    }));
    copy.layers = this.layers.map((l) => ({ ...l }));
    copy.cursor = { ...this.cursor };
    copy.nextClientId = this.nextClientId;
    copy.nextPresetIndex = this.nextPresetIndex;
    return copy;
  }

  getMonitor(name: string): MonitorInfo | undefined {
    return this.monitors.find((m) => m.name === name);
  }

  viewFor(monitor: string): TagSet {
    return this.views.get(monitor) ?? TagSet.FIRST;
  }

  activeTagIndexFor(monitor: string): number {
    return this.viewFor(monitor).first();
  }

  layoutFor(monitor: string, tagIndex: number): LayoutName {
    return this.layouts.get(tagKey(monitor, tagIndex)) ?? 'tile';
  }

  activeLayoutFor(monitor = this.activeMonitor): LayoutName {
    return this.layoutFor(monitor, this.activeTagIndexFor(monitor));
  }

  masterFactorFor(monitor: string, tagIndex: number): number {
    return this.masterFactors.get(tagKey(monitor, tagIndex)) ?? this.config.defaultMasterFactor;
  }

  masterCountFor(monitor: string, tagIndex: number): number {
    return this.masterCounts.get(tagKey(monitor, tagIndex)) ?? this.config.defaultMasterCount;
  }

  focusedIdFor(monitor = this.activeMonitor): number | null {
    return this.focusedPerMonitor.get(monitor) ?? null;
  }

  focusedClient(monitor = this.activeMonitor): ClientWindow | null {
    const id = this.focusedIdFor(monitor);
    if (id === null) return null;
    return this.clients.find((c) => c.id === id) ?? null;
  }

  visibleClientsFor(monitor = this.activeMonitor): ClientWindow[] {
    const view = this.viewFor(monitor);
    return this.clients.filter(
      (c) =>
        !c.minimized &&
        c.monitor === monitor &&
        TagSet.fromBits(c.tagsMask).intersects(view),
    );
  }

  clientCountForTag(monitor: string, tagIndex: number): number {
    const mask = TagSet.single(tagIndex);
    return this.clients.filter(
      (c) => !c.minimized && c.monitor === monitor && TagSet.fromBits(c.tagsMask).intersects(mask),
    ).length;
  }

  getScrollerState(monitor: string, tagIndex: number): ScrollerState {
    const key = tagKey(monitor, tagIndex);
    let state = this.scrollerStates.get(key);
    if (!state) {
      state = new ScrollerState();
      this.scrollerStates.set(key, state);
    }
    return state;
  }

  getDwindleTree(monitor: string, tagIndex: number): DwindleTree {
    const key = tagKey(monitor, tagIndex);
    let tree = this.dwindleTrees.get(key);
    if (!tree) {
      tree = new DwindleTree();
      this.dwindleTrees.set(key, tree);
    }
    return tree;
  }

  applyConfig(next: LayoutConfig): void {
    this.config = {
      ...next,
      scrollerProportionPreset: [...next.scrollerProportionPreset],
      tagRules: [...next.tagRules],
    };
    this.applyTagRulesToState();
    // Clamp active views if tagCount shrunk
    for (const mon of this.monitors) {
      const view = this.viewFor(mon.name);
      if (!view.within(this.config.tagCount)) {
        this.views.set(mon.name, TagSet.FIRST);
      }
    }
    this.arrangeAll();
  }

  private applyTagRulesToState(): void {
    for (const rule of this.config.tagRules) {
      const targetMonitors = rule.monitorName
        ? this.monitors.filter((m) => m.name === rule.monitorName)
        : this.monitors;
      const tagIndices = rule.idWildcard
        ? Array.from({ length: this.config.tagCount }, (_, i) => i)
        : rule.id !== null && rule.id >= 1 && rule.id <= MAX_TAGS
          ? [rule.id - 1]
          : [];
      for (const mon of targetMonitors) {
        for (const tagIdx of tagIndices) {
          const k = tagKey(mon.name, tagIdx);
          if (rule.layoutName) this.layouts.set(k, rule.layoutName);
          if (rule.masterFactor !== undefined) this.masterFactors.set(k, rule.masterFactor);
          if (rule.masterCount !== undefined) this.masterCounts.set(k, rule.masterCount);
        }
      }
    }
  }

  private scrollerDefaultsFor(monitor: string, tagIndex: number): TagScrollerDefaults {
    const base = tagScrollerDefaultsFromConfig(this.config);
    for (const rule of this.config.tagRules) {
      const monitorMatches = !rule.monitorName || rule.monitorName === monitor;
      const tagMatches = rule.idWildcard || rule.id === tagIndex + 1;
      if (monitorMatches && tagMatches) {
        if (rule.scrollerDefaultProportion !== undefined) {
          base.defaultProportion = rule.scrollerDefaultProportion;
        }
        if (rule.scrollerDefaultProportionSingle !== undefined) {
          base.defaultProportionSingle = rule.scrollerDefaultProportionSingle;
        }
        if (rule.scrollerIgnoreProportionSingle !== undefined) {
          base.ignoreProportionSingle = rule.scrollerIgnoreProportionSingle;
        }
      }
    }
    return base;
  }

  spawnWindow(opts?: {
    appid?: string;
    title?: string;
    monitor?: string;
    tagIndex?: number;
  }): ClientWindow {
    const preset = APP_PRESETS[this.nextPresetIndex % APP_PRESETS.length];
    this.nextPresetIndex += 1;

    const monitor = opts?.monitor ?? this.activeMonitor;
    const id = this.nextClientId;
    this.nextClientId += 1;

    const tagsMask =
      opts?.tagIndex !== undefined
        ? TagSet.single(opts.tagIndex).bits
        : this.viewFor(monitor).bits;

    const matchedPreset = opts?.appid
      ? APP_PRESETS.find((p) => p.appid === opts.appid) ?? preset
      : preset;

    const mon = this.getMonitor(monitor) ?? this.monitors[0];
    const floatW = Math.round(mon.width * 0.52);
    const floatH = Math.round(mon.height * 0.56);
    const offset = ((id - 1) % 5) * 28;

    const win: ClientWindow = {
      id,
      pid: 2100 + id * 17,
      title: opts?.title ?? `${matchedPreset.appid} #${id} — ${matchedPreset.title.split('—')[1]?.trim() ?? 'session'}`,
      appid: opts?.appid ?? matchedPreset.appid,
      monitor,
      tagsMask,
      isXwayland: Boolean(matchedPreset.isXwayland),
      floating: false,
      minimized: false,
      scratchpad: false,
      presentation: 'normal',
      geometry: { x: 0, y: 0, w: 0, h: 0 },
      floatingGeometry: {
        x: Math.round((mon.width - floatW) / 2) + offset - 40,
        y: Math.round((mon.height - floatH) / 2) + offset - 30,
        w: floatW,
        h: floatH,
      },
      accentHue: matchedPreset.accentHue,
      previewKind: matchedPreset.previewKind,
    };

    const prevFocus = this.focusedIdFor(monitor);
    this.clients.push(win);
    if (TagSet.fromBits(tagsMask).intersects(this.viewFor(monitor))) {
      this.prevFocusedPerMonitor.set(monitor, prevFocus);
      this.focusedPerMonitor.set(monitor, win.id);
    }
    this.arrangeAll();
    return win;
  }

  focusClient(id: number): void {
    const client = this.clients.find((c) => c.id === id);
    if (!client) return;
    this.activeMonitor = client.monitor;
    const prev = this.focusedIdFor(client.monitor);
    if (prev !== id) {
      this.prevFocusedPerMonitor.set(client.monitor, prev);
      this.focusedPerMonitor.set(client.monitor, id);
      this.arrangeAll();
    }
  }

  setView(tags: TagSet, toggle = false): void {
    const current = this.viewFor(this.activeMonitor);
    const next = toggle ? current.toggle(tags) : tags;
    if (!next.within(this.config.tagCount)) return;
    this.views.set(this.activeMonitor, next);
    this.ensureValidFocus(this.activeMonitor);
    this.arrangeAll();
  }

  viewAdjacentTags(direction: TagDirection, occupiedOnly: boolean): void {
    const current = this.viewFor(this.activeMonitor);
    const count = this.config.tagCount;
    if (!occupiedOnly) {
      const shifted = current.shift(direction, count, count, this.config.tagCarousel);
      if (shifted) this.setView(shifted, false);
      return;
    }
    const startIdx = current.first();
    for (let step = 1; step <= count; step += 1) {
      const raw = direction === 'next' ? startIdx + step : startIdx - step;
      if (!this.config.tagCarousel && (raw < 0 || raw >= count)) break;
      const idx = ((raw % count) + count) % count;
      if (this.clientCountForTag(this.activeMonitor, idx) > 0) {
        this.setView(TagSet.single(idx), false);
        return;
      }
    }
  }

  retagFocused(tags: TagSet, toggle = false, follow = false): void {
    const focused = this.focusedClient();
    if (!focused || !tags.within(this.config.tagCount)) return;
    const cur = TagSet.fromBits(focused.tagsMask);
    focused.tagsMask = toggle ? cur.toggle(tags).bits : tags.bits;
    if (follow && !toggle) {
      this.views.set(this.activeMonitor, tags);
    }
    this.ensureValidFocus(this.activeMonitor);
    this.arrangeAll();
  }

  setLayout(layout: LayoutName): void {
    const tagIdx = this.activeTagIndexFor(this.activeMonitor);
    this.layouts.set(tagKey(this.activeMonitor, tagIdx), layout);
    this.arrangeAll();
  }

  cycleFocus(backwards: boolean): void {
    const visible = this.visibleClientsFor(this.activeMonitor);
    if (visible.length === 0) return;
    const curId = this.focusedIdFor(this.activeMonitor);
    const idx = visible.findIndex((c) => c.id === curId);
    const nextIdx =
      idx === -1
        ? 0
        : backwards
          ? (idx - 1 + visible.length) % visible.length
          : (idx + 1) % visible.length;
    this.focusClient(visible[nextIdx].id);
  }

  focusDirection(dir: 'left' | 'right' | 'up' | 'down'): void {
    const focused = this.focusedClient();
    const visible = this.visibleClientsFor(this.activeMonitor);
    if (!focused || visible.length <= 1) return;
    const fx = focused.geometry.x + focused.geometry.w / 2;
    const fy = focused.geometry.y + focused.geometry.h / 2;
    let best: ClientWindow | null = null;
    let bestDist = Number.POSITIVE_INFINITY;

    for (const cand of visible) {
      if (cand.id === focused.id) continue;
      const cx = cand.geometry.x + cand.geometry.w / 2;
      const cy = cand.geometry.y + cand.geometry.h / 2;
      const dx = cx - fx;
      const dy = cy - fy;
      const matches =
        (dir === 'left' && dx < -1) ||
        (dir === 'right' && dx > 1) ||
        (dir === 'up' && dy < -1) ||
        (dir === 'down' && dy > 1);
      if (!matches) continue;
      const dist = Math.hypot(dx, dy);
      if (dist < bestDist) {
        bestDist = dist;
        best = cand;
      }
    }
    if (best) this.focusClient(best.id);
  }

  focusMonitor(target: string): void {
    if (target === 'left' || target === 'right' || target === 'prev' || target === 'next') {
      const idx = this.monitors.findIndex((m) => m.name === this.activeMonitor);
      const delta = target === 'left' || target === 'prev' ? -1 : 1;
      const next = this.monitors[(idx + delta + this.monitors.length) % this.monitors.length];
      this.activeMonitor = next.name;
      return;
    }
    const found = this.getMonitor(target);
    if (found) this.activeMonitor = found.name;
  }

  sendToMonitor(target: string, keepTags = false): void {
    const focused = this.focusedClient();
    if (!focused) return;
    let dest: MonitorInfo | undefined;
    if (target === 'left' || target === 'right' || target === 'prev' || target === 'next') {
      const idx = this.monitors.findIndex((m) => m.name === focused.monitor);
      const delta = target === 'left' || target === 'prev' ? -1 : 1;
      dest = this.monitors[(idx + delta + this.monitors.length) % this.monitors.length];
    } else {
      dest = this.getMonitor(target);
    }
    if (!dest || dest.name === focused.monitor) return;
    const oldMon = focused.monitor;
    focused.monitor = dest.name;
    if (!keepTags) {
      focused.tagsMask = this.viewFor(dest.name).bits;
    }
    this.ensureValidFocus(oldMon);
    this.focusedPerMonitor.set(dest.name, focused.id);
    this.arrangeAll();
  }

  setMasterFactor(deltaOrAbs: number): void {
    const tagIdx = this.activeTagIndexFor(this.activeMonitor);
    const k = tagKey(this.activeMonitor, tagIdx);
    const cur = this.masterFactorFor(this.activeMonitor, tagIdx);
    const next = deltaOrAbs <= 0.0 ? cur + deltaOrAbs : deltaOrAbs < 1.0 && deltaOrAbs >= 0.1 ? deltaOrAbs : cur + deltaOrAbs;
    this.masterFactors.set(k, clamp(Number(next.toFixed(3)), 0.1, 0.9));
    this.arrangeAll();
  }

  adjustMasterFactor(delta: number): void {
    const tagIdx = this.activeTagIndexFor(this.activeMonitor);
    const k = tagKey(this.activeMonitor, tagIdx);
    const cur = this.masterFactorFor(this.activeMonitor, tagIdx);
    this.masterFactors.set(k, clamp(Number((cur + delta).toFixed(3)), 0.1, 0.9));
    this.arrangeAll();
  }

  changeMasterCount(delta: number): void {
    const tagIdx = this.activeTagIndexFor(this.activeMonitor);
    const k = tagKey(this.activeMonitor, tagIdx);
    const cur = this.masterCountFor(this.activeMonitor, tagIdx);
    this.masterCounts.set(k, clamp(cur + delta, 0, 12));
    this.arrangeAll();
  }

  toggleFloating(): void {
    const focused = this.focusedClient();
    if (!focused) return;
    focused.floating = !focused.floating;
    if (focused.floating) {
      focused.presentation = 'normal';
    }
    this.arrangeAll();
  }

  togglePresentation(mode: WindowPresentation): void {
    const focused = this.focusedClient();
    if (!focused) return;
    focused.presentation = focused.presentation === mode ? 'normal' : mode;
    this.arrangeAll();
  }

  minimizeFocused(): void {
    const focused = this.focusedClient();
    if (!focused) return;
    focused.minimized = true;
    this.ensureValidFocus(focused.monitor);
    this.arrangeAll();
  }

  restoreMinimized(): void {
    const minimized = this.clients.find((c) => c.minimized && c.monitor === this.activeMonitor);
    if (!minimized) return;
    minimized.minimized = false;
    minimized.tagsMask = this.viewFor(this.activeMonitor).bits;
    this.focusedPerMonitor.set(this.activeMonitor, minimized.id);
    this.arrangeAll();
  }

  toggleScratchpad(): void {
    const existing = this.clients.find((c) => c.scratchpad);
    if (existing) {
      if (existing.minimized) {
        existing.minimized = false;
        existing.monitor = this.activeMonitor;
        existing.tagsMask = this.viewFor(this.activeMonitor).bits;
        existing.floating = true;
        this.focusedPerMonitor.set(this.activeMonitor, existing.id);
      } else {
        existing.minimized = true;
        this.ensureValidFocus(existing.monitor);
      }
      this.arrangeAll();
      return;
    }
    const focused = this.focusedClient();
    if (!focused) return;
    focused.scratchpad = true;
    focused.floating = true;
    const mon = this.getMonitor(focused.monitor) ?? this.monitors[0];
    const w = Math.round(mon.width * 0.72);
    const h = Math.round(mon.height * 0.72);
    focused.floatingGeometry = {
      x: Math.round((mon.width - w) / 2),
      y: Math.round((mon.height - h) / 2),
      w,
      h,
    };
    this.arrangeAll();
  }

  resizeFocused(dw: number, dh: number): void {
    const focused = this.focusedClient();
    if (!focused) return;
    if (focused.floating) {
      focused.floatingGeometry = {
        ...focused.floatingGeometry,
        w: Math.max(200, focused.floatingGeometry.w + dw),
        h: Math.max(140, focused.floatingGeometry.h + dh),
      };
      this.arrangeAll();
      return;
    }
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const layout = this.layoutFor(focused.monitor, tagIdx);
    if (layout === 'dwindle') {
      const tree = this.getDwindleTree(focused.monitor, tagIdx);
      tree.resizeStep(focused.id, dw, dh);
      this.arrangeAll();
    } else if (layout === 'scroller' || layout === 'vertical_scroller') {
      const axis: ScrollOrientation = layout === 'scroller' ? 'horizontal' : 'vertical';
      const st = this.getScrollerState(focused.monitor, tagIdx);
      const defaults = this.scrollerDefaultsFor(focused.monitor, tagIdx);
      st.resizeStep(focused.id, axis, focused.geometry, dw, dh, defaults.ignoreProportionSingle);
      this.arrangeAll();
    } else if (dw !== 0) {
      this.adjustMasterFactor(dw > 0 ? 0.05 : -0.05);
    }
  }

  moveFocused(dx: number, dy: number): void {
    const focused = this.focusedClient();
    if (!focused || !focused.floating) return;
    focused.floatingGeometry = {
      ...focused.floatingGeometry,
      x: focused.floatingGeometry.x + dx,
      y: focused.floatingGeometry.y + dy,
    };
    this.arrangeAll();
  }

  setProportion(proportion: number): void {
    const focused = this.focusedClient();
    if (!focused) return;
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const st = this.getScrollerState(focused.monitor, tagIdx);
    const defaults = this.scrollerDefaultsFor(focused.monitor, tagIdx);
    st.setProportion(focused.id, proportion, defaults.ignoreProportionSingle);
    this.arrangeAll();
  }

  switchProportionPreset(): void {
    const focused = this.focusedClient();
    if (!focused) return;
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const st = this.getScrollerState(focused.monitor, tagIdx);
    const defaults = this.scrollerDefaultsFor(focused.monitor, tagIdx);
    st.switchProportionPreset(
      focused.id,
      this.config.scrollerProportionPreset,
      defaults.ignoreProportionSingle,
    );
    this.arrangeAll();
  }

  scrollerStack(dir: StackDirection): void {
    const focused = this.focusedClient();
    if (!focused) return;
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const layout = this.layoutFor(focused.monitor, tagIdx);
    if (layout !== 'scroller' && layout !== 'vertical_scroller') return;
    const axis: ScrollOrientation = layout === 'scroller' ? 'horizontal' : 'vertical';
    const st = this.getScrollerState(focused.monitor, tagIdx);
    st.stackInDirection(focused.id, axis, dir);
    this.arrangeAll();
  }

  dwindleSetSplitDirection(mode: SplitDirectionMode): void {
    const focused = this.focusedClient();
    if (!focused) return;
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const tree = this.getDwindleTree(focused.monitor, tagIdx);
    tree.setSplitDirection(focused.id, mode);
    this.arrangeAll();
  }

  dwindleToggleCurrentSplit(): void {
    const focused = this.focusedClient();
    if (!focused) return;
    const tagIdx = this.activeTagIndexFor(focused.monitor);
    const tree = this.getDwindleTree(focused.monitor, tagIdx);
    tree.toggleCurrentSplit(focused.id);
    this.arrangeAll();
  }

  closeClient(id?: number): void {
    const targetId = id ?? this.focusedIdFor(this.activeMonitor);
    if (targetId === null) return;
    const idx = this.clients.findIndex((c) => c.id === targetId);
    if (idx === -1) return;
    const [removed] = this.clients.splice(idx, 1);

    // Clean up stateful layout structures across tags on that monitor
    for (let t = 0; t < this.config.tagCount; t += 1) {
      const k = tagKey(removed.monitor, t);
      this.dwindleTrees.get(k)?.remove(removed.id, this.config);
      this.scrollerStates.get(k)?.removeClient(removed.id);
    }

    this.ensureValidFocus(removed.monitor);
    this.arrangeAll();
  }

  private ensureValidFocus(monitor: string): void {
    const visible = this.visibleClientsFor(monitor);
    const curId = this.focusedIdFor(monitor);
    if (curId !== null && visible.some((c) => c.id === curId)) return;
    this.focusedPerMonitor.set(monitor, visible.length > 0 ? visible[0].id : null);
  }

  arrangeAll(): void {
    for (const mon of this.monitors) {
      this.arrangeMonitor(mon);
    }
  }

  private arrangeMonitor(mon: MonitorInfo): void {
    const visible = this.visibleClientsFor(mon.name);
    if (visible.length === 0) return;

    const tagIdx = this.activeTagIndexFor(mon.name);
    const layout = this.layoutFor(mon.name, tagIdx);
    const mfact = this.masterFactorFor(mon.name, tagIdx);
    const nmaster = this.masterCountFor(mon.name, tagIdx);
    const effectiveConfig: LayoutConfig = {
      ...this.config,
      defaultMasterFactor: mfact,
      defaultMasterCount: nmaster,
    };

    const tiled = visible.filter((c) => !c.floating && c.presentation === 'normal');
    const size = { w: mon.width, h: mon.height };
    const monBounds: Rect = { x: 0, y: 0, w: mon.width, h: mon.height };

    if (tiled.length > 0) {
      if (layout === 'dwindle') {
        const eff = computeEffectiveArea(size, tiled.length, effectiveConfig, false, false, false);
        const tree = this.getDwindleTree(mon.name, tagIdx);
        const pairs: Array<[number, Rect]> = tiled.map((c) => [c.id, c.geometry]);
        const rects = tree.syncAndArrange(
          eff.area,
          eff.innerMain,
          eff.innerCross,
          pairs,
          this.focusedIdFor(mon.name),
          this.prevFocusedPerMonitor.get(mon.name) ?? null,
          this.cursor,
          effectiveConfig,
        );
        for (const [cid, rect] of rects) {
          const client = tiled.find((c) => c.id === cid);
          if (client) client.geometry = rect;
        }
      } else if (layout === 'scroller' || layout === 'vertical_scroller') {
        const axis: ScrollOrientation = layout === 'scroller' ? 'horizontal' : 'vertical';
        const st = this.getScrollerState(mon.name, tagIdx);
        const defaults = this.scrollerDefaultsFor(mon.name, tagIdx);
        const pairs: Array<[number, Rect]> = tiled.map((c) => [c.id, c.geometry]);
        const rects = st.syncAndArrange(
          axis,
          monBounds,
          monBounds,
          pairs,
          this.focusedIdFor(mon.name),
          this.prevFocusedPerMonitor.get(mon.name) ?? null,
          effectiveConfig,
          defaults,
        );
        for (const [cid, rect] of rects) {
          const client = tiled.find((c) => c.id === cid);
          if (client) client.geometry = rect;
        }
      } else {
        const rects = arrangeLayout(layout, size, tiled.length, effectiveConfig);
        for (let i = 0; i < tiled.length; i += 1) {
          if (rects[i]) tiled[i].geometry = rects[i];
        }
      }
    }

    // Apply floating, maximized, and fullscreen geometries
    const effMax = computeEffectiveArea(size, 1, effectiveConfig, effectiveConfig.monocleNoGap, false, false);
    for (const c of visible) {
      if (c.presentation === 'fullscreen') {
        c.geometry = { x: 0, y: 0, w: mon.width, h: mon.height };
      } else if (c.presentation === 'maximized') {
        c.geometry = { ...effMax.area };
      } else if (c.floating) {
        c.geometry = { ...c.floatingGeometry };
      }
    }
  }
}
