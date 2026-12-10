export interface Point {
  x: number;
  y: number;
}

export interface Size {
  w: number;
  h: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type LayoutName =
  | 'tile'
  | 'scroller'
  | 'grid'
  | 'monocle'
  | 'deck'
  | 'center_tile'
  | 'right_tile'
  | 'vertical_scroller'
  | 'vertical_tile'
  | 'vertical_grid'
  | 'vertical_deck'
  | 'dwindle'
  | 'fair'
  | 'vertical_fair';

export interface LayoutMeta {
  index: number;
  symbol: string;
  name: LayoutName;
  label: string;
  category: 'master' | 'scroller' | 'grid' | 'tree' | 'stack';
}

export interface TagRuleConfig {
  id: number | null;
  idWildcard: boolean;
  layoutName?: LayoutName;
  masterCount?: number;
  masterFactor?: number;
  monitorName?: string;
  scrollerDefaultProportion?: number;
  scrollerDefaultProportionSingle?: number;
  scrollerIgnoreProportionSingle?: boolean;
}

export interface LayoutConfig {
  tagCount: number;
  tagCarousel: boolean;
  tagGather: boolean;
  gapInnerHorizontal: number;
  gapInnerVertical: number;
  gapOuterHorizontal: number;
  gapOuterVertical: number;
  smartGaps: boolean;
  monocleNoGap: boolean;
  defaultMasterFactor: number;
  defaultMasterCount: number;
  scrollerStructs: number;
  scrollerDefaultProportion: number;
  scrollerDefaultProportionSingle: number;
  scrollerIgnoreProportionSingle: boolean;
  scrollerFocusCenter: boolean;
  scrollerPreferCenter: boolean;
  scrollerPreferOverspread: boolean;
  scrollerProportionPreset: number[];
  edgeScrollerPointerFocus: boolean;
  edgeScrollerFocusAllowSpeed: number;
  dwindleVerticalSplit: number;
  dwindleHorizontalSplit: number;
  dwindlePreserveSplit: boolean;
  dwindleSmartSplit: boolean;
  dwindleDropSimpleSplit: boolean;
  dwindleManualSplit: boolean;
  dwindleSplitRatio: number;
  borderPx: number;
  borderRadius: number;
  rootColor: string;
  borderColor: string;
  focusColor: string;
  maximizedScreenColor: string;
  scratchpadColor: string;
  urgentColor: string;
  tagRules: TagRuleConfig[];
}

export const DEFAULT_LAYOUT_CONFIG: LayoutConfig = {
  tagCount: 9,
  tagCarousel: false,
  tagGather: false,
  gapInnerHorizontal: 5,
  gapInnerVertical: 5,
  gapOuterHorizontal: 10,
  gapOuterVertical: 10,
  smartGaps: false,
  monocleNoGap: false,
  defaultMasterFactor: 0.55,
  defaultMasterCount: 1,
  scrollerStructs: 20,
  scrollerDefaultProportion: 0.8,
  scrollerDefaultProportionSingle: 1.0,
  scrollerIgnoreProportionSingle: false,
  scrollerFocusCenter: false,
  scrollerPreferCenter: false,
  scrollerPreferOverspread: true,
  scrollerProportionPreset: [0.5, 0.8, 1.0],
  edgeScrollerPointerFocus: true,
  edgeScrollerFocusAllowSpeed: 0.0,
  dwindleVerticalSplit: 1,
  dwindleHorizontalSplit: 1,
  dwindlePreserveSplit: false,
  dwindleSmartSplit: false,
  dwindleDropSimpleSplit: true,
  dwindleManualSplit: false,
  dwindleSplitRatio: 0.5,
  borderPx: 3,
  borderRadius: 6,
  rootColor: '#201b14',
  borderColor: '#444444',
  focusColor: '#c9b890',
  maximizedScreenColor: '#89aa61',
  scratchpadColor: '#516c93',
  urgentColor: '#ad401f',
  tagRules: [],
};

export type WindowPresentation = 'normal' | 'maximized' | 'fullscreen';

export interface ClientWindow {
  id: number;
  pid: number;
  title: string;
  appid: string;
  monitor: string;
  tagsMask: number;
  isXwayland: boolean;
  floating: boolean;
  minimized: boolean;
  scratchpad: boolean;
  presentation: WindowPresentation;
  geometry: Rect;
  floatingGeometry: Rect;
  accentHue: string;
  previewKind: 'terminal' | 'editor' | 'browser' | 'monitor' | 'files';
}

export interface LayerSurface {
  monitor: string;
  layer: 'background' | 'bottom' | 'top' | 'overlay';
  name: string;
  exclusiveZone: number;
}

export interface MangoNotification {
  id: number;
  message: string;
  type: 'info' | 'warning' | 'error';
  timeoutMs: number;
}
