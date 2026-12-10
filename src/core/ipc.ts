import { DesktopEngine, MANGO_VERSION } from './desktop';
import { LAYOUT_LIST, layoutFromName, layoutMeta } from './layout';
import { TagSet } from './tags';
import type { ClientWindow } from './types';

export interface IpcExecutionResult {
  ok: boolean;
  command: string;
  response: Record<string, unknown>;
  mutated: boolean;
}

function parseAxisChange(raw: string): number | null {
  const cleaned = raw.trim();
  if (!/^[+-]?\d+$/.test(cleaned)) return null;
  return Number.parseInt(cleaned, 10);
}

function serializeClient(desktop: DesktopEngine, c: ClientWindow): Record<string, unknown> {
  const isVisible =
    !c.minimized && TagSet.fromBits(c.tagsMask).intersects(desktop.viewFor(c.monitor));
  return {
    id: c.id,
    pid: c.pid,
    title: c.title,
    appid: c.appid,
    monitor: c.monitor,
    tags: c.minimized ? [] : TagSet.fromBits(c.tagsMask).numbers(),
    is_xwayland: c.isXwayland,
    is_visible: isVisible,
    is_focused: desktop.focusedIdFor(desktop.activeMonitor) === c.id,
    is_fullscreen: c.presentation === 'fullscreen',
    is_maximized: c.presentation === 'maximized',
    is_floating: c.floating,
    is_minimized: c.minimized,
    is_scratchpad: c.scratchpad,
    x: c.geometry.x,
    y: c.geometry.y,
    width: c.geometry.w,
    height: c.geometry.h,
  };
}

function serializeTagsFor(desktop: DesktopEngine, monitorName: string): Array<Record<string, unknown>> {
  const view = desktop.viewFor(monitorName);
  const out: Array<Record<string, unknown>> = [];
  for (let i = 0; i < desktop.config.tagCount; i += 1) {
    const tag = TagSet.single(i);
    out.push({
      index: i + 1,
      is_active: view.intersects(tag),
      is_urgent: false,
      layout: layoutMeta(desktop.layoutFor(monitorName, i)).symbol,
      client_count: desktop.clientCountForTag(monitorName, i),
    });
  }
  return out;
}

function serializeMonitor(desktop: DesktopEngine, monitorName: string): Record<string, unknown> | null {
  const mon = desktop.getMonitor(monitorName);
  if (!mon) return null;
  const view = desktop.viewFor(mon.name);
  const meta = layoutMeta(desktop.layoutFor(mon.name, view.first()));
  const focused = desktop.focusedClient(mon.name);
  return {
    name: mon.name,
    active: mon.name === desktop.activeMonitor,
    is_hdr: false,
    is_vrr: false,
    x: mon.x,
    y: mon.y,
    width: mon.width,
    height: mon.height,
    scale: mon.scale,
    transform: mon.transform,
    layout_index: meta.index,
    layout_symbol: meta.symbol,
    tag_num: desktop.config.tagCount,
    tags: serializeTagsFor(desktop, mon.name),
    active_tags: view.numbers(),
    active_client: focused
      ? { id: focused.id, title: focused.title, appid: focused.appid }
      : { id: null, title: null, appid: null },
    keymode: 'default',
  };
}

export function executeMmsgCommand(desktop: DesktopEngine, rawLine: string): IpcExecutionResult {
  const line = rawLine.trim().replace(/^mmsg\s+/i, '');
  const tokens = line
    .split(/[,\s]+/)
    .map((t) => t.trim())
    .filter(Boolean);

  const err = (message: string): IpcExecutionResult => ({
    ok: false,
    command: rawLine.trim(),
    response: { error: message },
    mutated: false,
  });

  if (tokens.length === 0) return err('empty command');

  const [verb, ...args] = tokens;

  if (verb === 'get') {
    const [sub, ...rest] = args;
    switch (sub) {
      case 'version':
        return { ok: true, command: line, response: { version: MANGO_VERSION }, mutated: false };
      case 'keymode':
        return { ok: true, command: line, response: { keymode: 'default' }, mutated: false };
      case 'cursorpos':
        return {
          ok: true,
          command: line,
          response: { x: desktop.cursor.x, y: desktop.cursor.y, monitor: desktop.activeMonitor },
          mutated: false,
        };
      case 'layouts':
        return {
          ok: true,
          command: line,
          response: {
            layouts: LAYOUT_LIST.map((l) => ({ symbol: l.symbol, name: l.name })),
          },
          mutated: false,
        };
      case 'all-layers':
        return {
          ok: true,
          command: line,
          response: { layers: desktop.layers },
          mutated: false,
        };
      case 'all-monitors':
        return {
          ok: true,
          command: line,
          response: {
            monitors: desktop.monitors.map((m) => serializeMonitor(desktop, m.name)),
          },
          mutated: false,
        };
      case 'monitor': {
        if (!rest[0]) return err('missing monitor name');
        const mon = serializeMonitor(desktop, rest[0]);
        return mon
          ? { ok: true, command: line, response: mon, mutated: false }
          : err('monitor not found');
      }
      case 'all-tags':
        return {
          ok: true,
          command: line,
          response: {
            all_tags: desktop.monitors.map((m) => ({
              monitor: m.name,
              tags: serializeTagsFor(desktop, m.name),
            })),
          },
          mutated: false,
        };
      case 'tags': {
        if (!rest[0] || !desktop.getMonitor(rest[0])) return err('monitor not found');
        return {
          ok: true,
          command: line,
          response: {
            monitor: rest[0],
            tags: serializeTagsFor(desktop, rest[0]),
            active_tags: desktop.viewFor(rest[0]).numbers(),
          },
          mutated: false,
        };
      }
      case 'tag': {
        const [monName, idxRaw] = rest;
        const idx = idxRaw ? Number.parseInt(idxRaw, 10) : Number.NaN;
        if (
          !monName ||
          !desktop.getMonitor(monName) ||
          !Number.isInteger(idx) ||
          idx < 1 ||
          idx > desktop.config.tagCount
        ) {
          return err('invalid monitor or tag index');
        }
        const tag = TagSet.single(idx - 1);
        const focused = desktop.focusedClient(monName);
        return {
          ok: true,
          command: line,
          response: {
            monitor: monName,
            tag_index: idx,
            is_active: desktop.viewFor(monName).intersects(tag),
            is_urgent: false,
            client_count: desktop.clientCountForTag(monName, idx - 1),
            focused_client: focused ? TagSet.fromBits(focused.tagsMask).intersects(tag) : false,
          },
          mutated: false,
        };
      }
      case 'all-clients':
        return {
          ok: true,
          command: line,
          response: { clients: desktop.clients.map((c) => serializeClient(desktop, c)) },
          mutated: false,
        };
      case 'client': {
        const id = rest[0] ? Number.parseInt(rest[0], 10) : Number.NaN;
        const found = desktop.clients.find((c) => c.id === id);
        return found
          ? { ok: true, command: line, response: serializeClient(desktop, found), mutated: false }
          : err('client not found');
      }
      case 'focusing-client': {
        const focused = desktop.focusedClient();
        return focused
          ? { ok: true, command: line, response: serializeClient(desktop, focused), mutated: false }
          : err('no focused client');
      }
      default:
        return err(`unknown get query '${sub ?? ''}'`);
    }
  }

  if (verb === 'dispatch') {
    const [action, ...rest] = args;
    const ok = (): IpcExecutionResult => ({
      ok: true,
      command: line,
      response: { success: true },
      mutated: true,
    });

    switch (action) {
      case 'view':
      case 'toggleview':
      case 'tag':
      case 'toggletag': {
        if (!rest[0]) return err('invalid tags');
        const tags = TagSet.parse(rest[0]);
        if (!tags) return err('invalid tags');
        if (!tags.within(desktop.config.tagCount)) {
          return err('tag is outside the configured range');
        }
        if (action === 'view') desktop.setView(tags, false);
        else if (action === 'toggleview') desktop.setView(tags, true);
        else if (action === 'tag') desktop.retagFocused(tags, false, false);
        else desktop.retagFocused(tags, true, false);
        return ok();
      }
      case 'viewtoleft':
        desktop.viewAdjacentTags('previous', false);
        return ok();
      case 'viewtoright':
        desktop.viewAdjacentTags('next', false);
        return ok();
      case 'viewtoleft_have_client':
      case 'viewprev_have_client':
        desktop.viewAdjacentTags('previous', true);
        return ok();
      case 'viewtoright_have_client':
      case 'viewnext_have_client':
        desktop.viewAdjacentTags('next', true);
        return ok();
      case 'setlayout': {
        const name = rest[0] ? layoutFromName(rest[0]) : null;
        if (!name) return err('unsupported layout');
        desktop.setLayout(name);
        return ok();
      }
      case 'focusstack': {
        const backwards = rest[0] ? rest[0].toLowerCase() !== 'next' : true;
        desktop.cycleFocus(backwards);
        return ok();
      }
      case 'focusdir': {
        const dir = rest[0]?.toLowerCase();
        if (dir !== 'left' && dir !== 'right' && dir !== 'up' && dir !== 'down') {
          return err('invalid focus direction');
        }
        desktop.focusDirection(dir);
        return ok();
      }
      case 'focusmon': {
        if (!rest[0]) return err('missing monitor target');
        desktop.focusMonitor(rest[0]);
        return ok();
      }
      case 'tagmon': {
        if (!rest[0]) return err('missing monitor target');
        desktop.sendToMonitor(rest[0], rest[1] === '1');
        return ok();
      }
      case 'setmfact': {
        const adj = rest[0] ? Number.parseFloat(rest[0]) : Number.NaN;
        if (!Number.isFinite(adj)) return err('invalid master factor');
        desktop.adjustMasterFactor(adj);
        return ok();
      }
      case 'incnmaster': {
        const adj = rest[0] ? Number.parseInt(rest[0], 10) : Number.NaN;
        if (!Number.isInteger(adj)) return err('invalid master count');
        desktop.changeMasterCount(adj);
        return ok();
      }
      case 'set_proportion': {
        const p = rest[0] ? Number.parseFloat(rest[0]) : Number.NaN;
        if (!Number.isFinite(p)) return err('invalid proportion');
        desktop.setProportion(p);
        return ok();
      }
      case 'switch_proportion_preset':
        desktop.switchProportionPreset();
        return ok();
      case 'scroller_stack': {
        const dir = rest[0]?.toLowerCase();
        if (dir !== 'left' && dir !== 'right' && dir !== 'up' && dir !== 'down') {
          return err('invalid stack direction');
        }
        desktop.scrollerStack(dir);
        return ok();
      }
      case 'dwindle_toggle_split_direction':
        desktop.dwindleSetSplitDirection('toggle');
        return ok();
      case 'dwindle_split_horizontal':
        desktop.dwindleSetSplitDirection('horizontal');
        return ok();
      case 'dwindle_split_vertical':
        desktop.dwindleSetSplitDirection('vertical');
        return ok();
      case 'dwindle_toggle_current_split':
        desktop.dwindleToggleCurrentSplit();
        return ok();
      case 'resizewin': {
        const dw = rest[0] ? parseAxisChange(rest[0]) : null;
        const dh = rest[1] ? parseAxisChange(rest[1]) : 0;
        if (dw === null || dh === null) return err('invalid resize delta');
        desktop.resizeFocused(dw, dh);
        return ok();
      }
      case 'movewin': {
        const dx = rest[0] ? parseAxisChange(rest[0]) : null;
        const dy = rest[1] ? parseAxisChange(rest[1]) : 0;
        if (dx === null || dy === null) return err('invalid move delta');
        desktop.moveFocused(dx, dy);
        return ok();
      }
      case 'togglefloating':
        desktop.toggleFloating();
        return ok();
      case 'togglefullscreen':
        desktop.togglePresentation('fullscreen');
        return ok();
      case 'togglemaximizescreen':
        desktop.togglePresentation('maximized');
        return ok();
      case 'minimized':
        desktop.minimizeFocused();
        return ok();
      case 'restore_minimized':
        desktop.restoreMinimized();
        return ok();
      case 'toggle_scratchpad':
        desktop.toggleScratchpad();
        return ok();
      case 'killclient':
        desktop.closeClient();
        return ok();
      default:
        return err(`unknown dispatch function '${action ?? ''}'`);
    }
  }

  return err('unknown command (expected get or dispatch)');
}
