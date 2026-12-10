import { layoutFromName } from './layout';
import { MAX_TAGS } from './tags';
import { DEFAULT_LAYOUT_CONFIG, type LayoutConfig, type TagRuleConfig } from './types';

export interface ConfigDiagnostic {
  line: number;
  severity: 'error' | 'deferred';
  key: string;
  message: string;
}

export interface ConfigParseResult {
  config: LayoutConfig;
  appliedKeys: string[];
  diagnostics: ConfigDiagnostic[];
  format: 'toml' | 'conf';
}

const DEFERRED_GLOBAL_KEYS: Record<string, string> = {
  blur: 'blur and shader effects are simulated only in native Wayland GPU sessions',
  blur_layer: 'layer blur is deferred to native renderer',
  blur_optimized: 'blur optimization is deferred to native renderer',
  shadows: 'compositor shadows are deferred to native renderer',
  layer_shadows: 'layer shadows are deferred to native renderer',
  shadow_only_floating: 'shadow scoping is deferred to native renderer',
  animations: 'native compositor animation engine is simulated via CSS transitions',
  layer_animations: 'layer animations are deferred to native renderer',
  animation_type_open: 'animation presets are deferred to native renderer',
  animation_type_close: 'animation presets are deferred to native renderer',
  animation_fade_in: 'fade-in curve is deferred to native renderer',
  animation_fade_out: 'fade-out curve is deferred to native renderer',
  animation_duration_move: 'move duration is deferred to native renderer',
  animation_duration_open: 'open duration is deferred to native renderer',
  animation_duration_tag: 'tag duration is deferred to native renderer',
  animation_duration_close: 'close duration is deferred to native renderer',
  new_is_master: 'new_is_master ordering is deferred in port inventory',
  sloppy_focus: 'pointer sloppy_focus is deferred to libinput backend',
  warp_cursor: 'cursor warping is deferred to native Wayland seat',
  repeat_rate: 'XKB repeat rate is deferred to libinput backend',
  repeat_delay: 'XKB repeat delay is deferred to libinput backend',
  xkb_rules_layout: 'XKB layout is deferred to libinput backend',
  tap_to_click: 'trackpad options are deferred to libinput backend',
  disable_trackpad: 'trackpad options are deferred to libinput backend',
  mouse_natural_scrolling: 'pointer natural scrolling is deferred to libinput backend',
  cursor_size: 'cursor theme/size is deferred to Wayland cursor backend',
  monocle_tab_mode: 'tab bar rendering is deferred in port inventory',
  deck_tab_mode: 'tab bar rendering is deferred in port inventory',
  monocle_no_border: 'monocle border override is deferred',
  no_border_when_single: 'single-window border hiding is deferred',
};

function parseStrictBool(raw: string): boolean | null {
  const v = raw.trim().toLowerCase();
  if (v === '1' || v === 'true' || v === 'yes' || v === 'on') return true;
  if (v === '0' || v === 'false' || v === 'no' || v === 'off') return false;
  return null;
}

function parseRangedInt(raw: string, min: number, max: number): number | null {
  const t = raw.trim();
  if (!/^-?\d+$/.test(t)) return null;
  const n = Number.parseInt(t, 10);
  if (!Number.isFinite(n) || n < min || n > max) return null;
  return n;
}

function parseRangedFloat(raw: string, min: number, max: number): number | null {
  const t = raw.trim();
  if (!/^-?\d+(\.\d+)?$/.test(t)) return null;
  const n = Number.parseFloat(t);
  if (!Number.isFinite(n) || n < min || n > max) return null;
  return n;
}

function parseHexColor(raw: string): string | null {
  const t = raw.trim().replace(/^["']|["']$/g, '');
  if (/^0x[0-9a-fA-F]{8}$/.test(t)) {
    return `#${t.slice(2, 8).toLowerCase()}`;
  }
  if (/^0x[0-9a-fA-F]{6}$/.test(t)) {
    return `#${t.slice(2, 8).toLowerCase()}`;
  }
  if (/^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(t)) {
    return t.slice(0, 7).toLowerCase();
  }
  return null;
}

function stripQuotes(raw: string): string {
  const t = raw.trim();
  if ((t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"))) {
    return t.slice(1, -1);
  }
  return t;
}

function stripInlineComment(line: string): string {
  let inQuotes: '"' | "'" | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (inQuotes) {
      if (ch === inQuotes) inQuotes = null;
    } else if (ch === '"' || ch === "'") {
      inQuotes = ch;
    } else if (ch === '#') {
      return line.slice(0, i);
    }
  }
  return line;
}

function applyGlobalKey(
  cfg: LayoutConfig,
  key: string,
  rawValue: string,
  line: number,
  appliedKeys: string[],
  diagnostics: ConfigDiagnostic[],
): void {
  const val = rawValue.trim();

  const recordErr = (message: string) => {
    diagnostics.push({ line, severity: 'error', key, message });
  };

  switch (key) {
    case 'tag_num': {
      const n = parseRangedInt(val, 1, MAX_TAGS);
      if (n === null) recordErr(`expected integer 1..=${MAX_TAGS}, got '${val}'`);
      else {
        cfg.tagCount = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'tag_carousel': {
      const b = parseStrictBool(val);
      if (b === null) recordErr(`expected boolean (0/1/true/false), got '${val}'`);
      else {
        cfg.tagCarousel = b;
        appliedKeys.push(key);
      }
      return;
    }
    case 'tag_gather': {
      const b = parseStrictBool(val);
      if (b === null) recordErr(`expected boolean (0/1/true/false), got '${val}'`);
      else {
        cfg.tagGather = b;
        appliedKeys.push(key);
      }
      return;
    }
    case 'gap_inner_horizontal':
    case 'gap_inner_vertical':
    case 'gap_outer_horizontal':
    case 'gap_outer_vertical':
    case 'scroller_structs': {
      const n = parseRangedInt(val, 0, 1000);
      if (n === null) recordErr(`expected integer 0..=1000, got '${val}'`);
      else {
        if (key === 'gap_inner_horizontal') cfg.gapInnerHorizontal = n;
        else if (key === 'gap_inner_vertical') cfg.gapInnerVertical = n;
        else if (key === 'gap_outer_horizontal') cfg.gapOuterHorizontal = n;
        else if (key === 'gap_outer_vertical') cfg.gapOuterVertical = n;
        else cfg.scrollerStructs = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'smart_gaps':
    case 'monocle_no_gap':
    case 'scroller_ignore_proportion_single':
    case 'scroller_focus_center':
    case 'scroller_prefer_center':
    case 'scroller_prefer_overspread':
    case 'edge_scroller_pointer_focus':
    case 'dwindle_preserve_split':
    case 'dwindle_smart_split':
    case 'dwindle_drop_simple_split':
    case 'dwindle_manual_split': {
      const b = parseStrictBool(val);
      if (b === null) recordErr(`expected boolean (0/1/true/false), got '${val}'`);
      else {
        if (key === 'smart_gaps') cfg.smartGaps = b;
        else if (key === 'monocle_no_gap') cfg.monocleNoGap = b;
        else if (key === 'scroller_ignore_proportion_single') cfg.scrollerIgnoreProportionSingle = b;
        else if (key === 'scroller_focus_center') cfg.scrollerFocusCenter = b;
        else if (key === 'scroller_prefer_center') cfg.scrollerPreferCenter = b;
        else if (key === 'scroller_prefer_overspread') cfg.scrollerPreferOverspread = b;
        else if (key === 'edge_scroller_pointer_focus') cfg.edgeScrollerPointerFocus = b;
        else if (key === 'dwindle_preserve_split') cfg.dwindlePreserveSplit = b;
        else if (key === 'dwindle_smart_split') cfg.dwindleSmartSplit = b;
        else if (key === 'dwindle_drop_simple_split') cfg.dwindleDropSimpleSplit = b;
        else cfg.dwindleManualSplit = b;
        appliedKeys.push(key);
      }
      return;
    }
    case 'default_master_factor': {
      const f = parseRangedFloat(val, 0.1, 0.9);
      if (f === null) recordErr(`expected float 0.1..=0.9, got '${val}'`);
      else {
        cfg.defaultMasterFactor = f;
        appliedKeys.push(key);
      }
      return;
    }
    case 'default_master_count': {
      const n = parseRangedInt(val, 1, 99);
      if (n === null) recordErr(`expected integer 1..=99, got '${val}'`);
      else {
        cfg.defaultMasterCount = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'scroller_default_proportion':
    case 'scroller_default_proportion_single': {
      const f = parseRangedFloat(val, 0.1, 1.0);
      if (f === null) recordErr(`expected float 0.1..=1.0, got '${val}'`);
      else {
        if (key === 'scroller_default_proportion') cfg.scrollerDefaultProportion = f;
        else cfg.scrollerDefaultProportionSingle = f;
        appliedKeys.push(key);
      }
      return;
    }
    case 'scroller_proportion_preset': {
      const cleaned = val.replace(/^\[|\]$/g, '');
      const tokens = cleaned.split(',').map((s) => s.trim());
      const presets: number[] = [];
      for (const tok of tokens) {
        if (!tok) {
          recordErr(`empty float element in 'scroller_proportion_preset'`);
          return;
        }
        const f = parseRangedFloat(tok, 0.1, 1.0);
        if (f === null) {
          recordErr(`preset value '${tok}' out of range 0.1..=1.0`);
          return;
        }
        presets.push(f);
      }
      cfg.scrollerProportionPreset = presets;
      appliedKeys.push(key);
      return;
    }
    case 'dwindle_vertical_split':
    case 'dwindle_horizontal_split': {
      const n = parseRangedInt(val, 0, 2);
      if (n === null) recordErr(`expected integer 0..=2, got '${val}'`);
      else {
        if (key === 'dwindle_vertical_split') cfg.dwindleVerticalSplit = n;
        else cfg.dwindleHorizontalSplit = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'dwindle_split_ratio': {
      const f = parseRangedFloat(val, 0.05, 0.95);
      if (f === null) recordErr(`expected float 0.05..=0.95, got '${val}'`);
      else {
        cfg.dwindleSplitRatio = f;
        appliedKeys.push(key);
      }
      return;
    }
    case 'border_px': {
      const n = parseRangedInt(val, 0, 24);
      if (n === null) recordErr(`expected integer 0..=24, got '${val}'`);
      else {
        cfg.borderPx = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'border_radius': {
      const n = parseRangedInt(val, 0, 32);
      if (n === null) recordErr(`expected integer 0..=32, got '${val}'`);
      else {
        cfg.borderRadius = n;
        appliedKeys.push(key);
      }
      return;
    }
    case 'root_color':
    case 'border_color':
    case 'focus_color':
    case 'maximized_screen_color':
    case 'scratchpad_color':
    case 'urgent_color': {
      const c = parseHexColor(val);
      if (!c) recordErr(`invalid color '${val}' (expected 0xRRGGBBAA or #RRGGBB)`);
      else {
        if (key === 'root_color') cfg.rootColor = c;
        else if (key === 'border_color') cfg.borderColor = c;
        else if (key === 'focus_color') cfg.focusColor = c;
        else if (key === 'maximized_screen_color') cfg.maximizedScreenColor = c;
        else if (key === 'scratchpad_color') cfg.scratchpadColor = c;
        else cfg.urgentColor = c;
        appliedKeys.push(key);
      }
      return;
    }
    default: {
      if (DEFERRED_GLOBAL_KEYS[key]) {
        diagnostics.push({
          line,
          severity: 'deferred',
          key,
          message: DEFERRED_GLOBAL_KEYS[key],
        });
      } else {
        recordErr(`unknown Mango configuration option '${key}'`);
      }
    }
  }
}

function applyTagRuleField(
  rule: TagRuleConfig,
  key: string,
  rawVal: string,
  line: number,
  diagnostics: ConfigDiagnostic[],
): void {
  const val = stripQuotes(rawVal);
  switch (key) {
    case 'id':
      if (val === '*') {
        rule.idWildcard = true;
        rule.id = null;
      } else {
        const id = parseRangedInt(val, 1, MAX_TAGS);
        if (id === null) {
          diagnostics.push({
            line,
            severity: 'error',
            key: 'tag_rule.id',
            message: `invalid tag id '${val}' (expected 1..=${MAX_TAGS} or '*')`,
          });
        } else {
          rule.id = id;
          rule.idWildcard = false;
        }
      }
      return;
    case 'layout_name': {
      const layout = layoutFromName(val);
      if (!layout) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.layout_name',
          message: `unknown layout '${val}'`,
        });
      } else {
        rule.layoutName = layout;
      }
      return;
    }
    case 'master_count': {
      const n = parseRangedInt(val, 1, 99);
      if (n === null) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.master_count',
          message: `invalid master_count '${val}'`,
        });
      } else {
        rule.masterCount = n;
      }
      return;
    }
    case 'master_factor': {
      const f = parseRangedFloat(val, 0.1, 0.9);
      if (f === null) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.master_factor',
          message: `invalid master_factor '${val}'`,
        });
      } else {
        rule.masterFactor = f;
      }
      return;
    }
    case 'monitor_name':
      rule.monitorName = val;
      return;
    case 'scroller_default_proportion': {
      const f = parseRangedFloat(val, 0.1, 1.0);
      if (f === null) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.scroller_default_proportion',
          message: `invalid proportion '${val}'`,
        });
      } else {
        rule.scrollerDefaultProportion = f;
      }
      return;
    }
    case 'scroller_default_proportion_single': {
      const f = parseRangedFloat(val, 0.1, 1.0);
      if (f === null) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.scroller_default_proportion_single',
          message: `invalid single proportion '${val}'`,
        });
      } else {
        rule.scrollerDefaultProportionSingle = f;
      }
      return;
    }
    case 'scroller_ignore_proportion_single': {
      const b = parseStrictBool(val);
      if (b === null) {
        diagnostics.push({
          line,
          severity: 'error',
          key: 'tag_rule.scroller_ignore_proportion_single',
          message: `invalid boolean '${val}'`,
        });
      } else {
        rule.scrollerIgnoreProportionSingle = b;
      }
      return;
    }
    default:
      diagnostics.push({
        line,
        severity: 'error',
        key: `tag_rule.${key}`,
        message: `unknown tag_rule option '${key}'`,
      });
  }
}

export function parseMangoConfig(source: string): ConfigParseResult {
  const cfg: LayoutConfig = {
    ...DEFAULT_LAYOUT_CONFIG,
    scrollerProportionPreset: [...DEFAULT_LAYOUT_CONFIG.scrollerProportionPreset],
    tagRules: [],
  };
  const appliedKeys: string[] = [];
  const diagnostics: ConfigDiagnostic[] = [];

  const lines = source.split(/\r?\n/);
  const isToml = lines.some((l) => /^\s*\[+[^\]]+\]+\s*$/.test(l));
  let section: 'global' | 'tag_rule' | 'other' = 'global';
  let currentTagRule: TagRuleConfig | null = null;

  const flushTagRule = () => {
    if (currentTagRule) {
      cfg.tagRules.push(currentTagRule);
      currentTagRule = null;
    }
  };

  for (let i = 0; i < lines.length; i += 1) {
    const lineNo = i + 1;
    const cleaned = stripInlineComment(lines[i]).trim();
    if (!cleaned) continue;

    if (cleaned.startsWith('[[') && cleaned.endsWith(']]')) {
      flushTagRule();
      const header = cleaned.slice(2, -2).trim();
      if (header === 'rule.tag_rule') {
        section = 'tag_rule';
        currentTagRule = { id: null, idWildcard: false };
      } else {
        section = 'other';
        diagnostics.push({
          line: lineNo,
          severity: 'deferred',
          key: header,
          message: `section [[${header}]] is parsed cleanly and deferred beyond tag_rule`,
        });
      }
      continue;
    }

    if (cleaned.startsWith('[') && cleaned.endsWith(']')) {
      flushTagRule();
      const header = cleaned.slice(1, -1).trim();
      if (header === 'global') {
        section = 'global';
      } else {
        section = 'other';
        diagnostics.push({
          line: lineNo,
          severity: 'deferred',
          key: header,
          message: `section [${header}] is parsed cleanly; runtime binding tables use built-in shortcuts`,
        });
      }
      continue;
    }

    const eqIdx = cleaned.indexOf('=');
    if (eqIdx === -1) {
      diagnostics.push({
        line: lineNo,
        severity: 'error',
        key: 'syntax',
        message: `expected 'key = value' assignment`,
      });
      continue;
    }

    const key = cleaned.slice(0, eqIdx).trim();
    const rawVal = cleaned.slice(eqIdx + 1).trim();

    if (section === 'tag_rule' && currentTagRule) {
      applyTagRuleField(currentTagRule, key, rawVal, lineNo, diagnostics);
      continue;
    }

    if (section === 'other') {
      continue;
    }

    if (key === 'tagrule') {
      const rule: TagRuleConfig = { id: null, idWildcard: false };
      for (const pair of rawVal.split(',')) {
        const colon = pair.indexOf(':');
        if (colon === -1) continue;
        applyTagRuleField(rule, pair.slice(0, colon).trim(), pair.slice(colon + 1).trim(), lineNo, diagnostics);
      }
      cfg.tagRules.push(rule);
      appliedKeys.push('tagrule');
      continue;
    }

    applyGlobalKey(cfg, key, rawVal, lineNo, appliedKeys, diagnostics);
  }

  flushTagRule();

  return {
    config: cfg,
    appliedKeys,
    diagnostics,
    format: isToml ? 'toml' : 'conf',
  };
}

export function serializeMangoToml(cfg: LayoutConfig): string {
  const presets = cfg.scrollerProportionPreset.map((n) => n.toFixed(1)).join(', ');
  const hex = (color: string) => `0x${color.replace('#', '')}ff`;
  const lines = [
    '[global]',
    '# Gaps & Master-Stack',
    `gap_inner_horizontal = ${cfg.gapInnerHorizontal}`,
    `gap_inner_vertical = ${cfg.gapInnerVertical}`,
    `gap_outer_horizontal = ${cfg.gapOuterHorizontal}`,
    `gap_outer_vertical = ${cfg.gapOuterVertical}`,
    `smart_gaps = ${cfg.smartGaps ? 1 : 0}`,
    `monocle_no_gap = ${cfg.monocleNoGap ? 1 : 0}`,
    `default_master_factor = ${cfg.defaultMasterFactor.toFixed(2)}`,
    `default_master_count = ${cfg.defaultMasterCount}`,
    `tag_num = ${cfg.tagCount}`,
    `tag_carousel = ${cfg.tagCarousel ? 1 : 0}`,
    '',
    '# Scroller Layout',
    `scroller_structs = ${cfg.scrollerStructs}`,
    `scroller_default_proportion = ${cfg.scrollerDefaultProportion.toFixed(2)}`,
    `scroller_default_proportion_single = ${cfg.scrollerDefaultProportionSingle.toFixed(2)}`,
    `scroller_ignore_proportion_single = ${cfg.scrollerIgnoreProportionSingle ? 1 : 0}`,
    `scroller_focus_center = ${cfg.scrollerFocusCenter ? 1 : 0}`,
    `scroller_prefer_center = ${cfg.scrollerPreferCenter ? 1 : 0}`,
    `scroller_prefer_overspread = ${cfg.scrollerPreferOverspread ? 1 : 0}`,
    `scroller_proportion_preset = [${presets}]`,
    '',
    '# Dwindle Layout',
    `dwindle_split_ratio = ${cfg.dwindleSplitRatio.toFixed(2)}`,
    `dwindle_smart_split = ${cfg.dwindleSmartSplit ? 1 : 0}`,
    `dwindle_manual_split = ${cfg.dwindleManualSplit ? 1 : 0}`,
    `dwindle_preserve_split = ${cfg.dwindlePreserveSplit ? 1 : 0}`,
    `dwindle_horizontal_split = ${cfg.dwindleHorizontalSplit}`,
    `dwindle_vertical_split = ${cfg.dwindleVerticalSplit}`,
    '',
    '# Appearance',
    `border_px = ${cfg.borderPx}`,
    `border_radius = ${cfg.borderRadius}`,
    `root_color = ${hex(cfg.rootColor)}`,
    `border_color = ${hex(cfg.borderColor)}`,
    `focus_color = ${hex(cfg.focusColor)}`,
    `maximized_screen_color = ${hex(cfg.maximizedScreenColor)}`,
    `scratchpad_color = ${hex(cfg.scratchpadColor)}`,
  ];

  const rules =
    cfg.tagRules.length > 0
      ? cfg.tagRules
      : [
          { id: 1, idWildcard: false, layoutName: 'tile' as const },
          { id: 2, idWildcard: false, layoutName: 'dwindle' as const },
          { id: 3, idWildcard: false, layoutName: 'scroller' as const },
        ];

  for (const rule of rules) {
    lines.push('', '[[rule.tag_rule]]');
    lines.push(`id = ${rule.idWildcard ? '"*"' : (rule.id ?? 1)}`);
    if (rule.layoutName) lines.push(`layout_name = "${rule.layoutName}"`);
    if (rule.masterFactor !== undefined) lines.push(`master_factor = ${rule.masterFactor.toFixed(2)}`);
    if (rule.masterCount !== undefined) lines.push(`master_count = ${rule.masterCount}`);
  }

  return lines.join('\n');
}
