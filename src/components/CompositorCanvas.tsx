import {
  ArrowLeftRight,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Expand,
  Eye,
  Layers,
  Maximize2,
  Minimize2,
  PictureInPicture2,
  Plus,
  Rows2,
  Send,
  Trash2,
} from 'lucide-react';
import { DesktopEngine } from '../core/desktop';
import { layoutMeta } from '../core/layout';
import type { StackDirection } from '../core/scroll';
import type { ClientWindow, LayoutConfig } from '../core/types';

interface CompositorCanvasProps {
  desktop: DesktopEngine;
  onFocusClient: (id: number) => void;
  onSpawnWindow: () => void;
  onToggleFloating: () => void;
  onToggleMaximized: () => void;
  onToggleFullscreen: () => void;
  onMinimize: () => void;
  onRestoreMinimized: () => void;
  onToggleScratchpad: () => void;
  onSendToOtherMonitor: () => void;
  onCloseClient: (id?: number) => void;
  onCycleFocus: (backwards: boolean) => void;
  onSwitchProportionPreset: () => void;
  onSetProportion: (p: number) => void;
  onScrollerStack: (dir: StackDirection) => void;
  onDwindleToggleSplitDir: () => void;
  onDwindleToggleCurrentSplit: () => void;
  onPatchConfig: (patch: Partial<LayoutConfig>) => void;
}

function WindowInterior({ client }: { client: ClientWindow }) {
  switch (client.previewKind) {
    case 'terminal':
      return (
        <div className="font-mono text-[11px] leading-relaxed text-[#CFC8BE] space-y-1 overflow-hidden select-none">
          <p className="text-[#89AA61]">$ cargo test --locked</p>
          <p className="text-[#9B9286]">running 42 tests — layout::dwindle, layout::scroll, tags</p>
          <p className="text-[#DFD8CE]">test result: ok. 42 passed; 0 failed</p>
          <p className="text-[#E5A424] pt-1">$ mmsg get monitor {client.monitor}</p>
        </div>
      );
    case 'editor':
      return (
        <div className="font-mono text-[11px] leading-relaxed text-[#CFC8BE] space-y-0.5 overflow-hidden select-none">
          <p className="text-[#787066]">118  let mfact = config.default_master_factor;</p>
          <p className="text-[#DFD8CE]">119  let nmaster = config.default_master_count;</p>
          <p className="text-[#E5A424]">120  match self &#123;</p>
          <p className="text-[#89AA61]">121    Self::Tile =&gt; tile(area, arranged_size.w, ...),</p>
          <p className="text-[#9B9286]">122    Self::Dwindle =&gt; tree.assign(area, ...),</p>
        </div>
      );
    case 'browser':
      return (
        <div className="text-xs text-[#CFC8BE] space-y-1.5 overflow-hidden select-none">
          <p className="font-semibold text-[#F5F1EB]">Mango 0.19.13 — Layout Architecture</p>
          <p className="text-[11px] text-[#9B9286] leading-relaxed">
            Per-output tag isolation across 14 tiling, scrolling, deck, grid, fair, and persistent
            dwindle binary trees.
          </p>
          <div className="pt-1 font-mono text-[11px] text-[#9B9286]">
            wayland-1 · xdg_toplevel · zwlr_layer_shell_v1
          </div>
        </div>
      );
    case 'monitor':
      return (
        <div className="font-mono text-[11px] text-[#CFC8BE] space-y-1.5 overflow-hidden select-none">
          <div className="flex justify-between text-[#9B9286]">
            <span>compositor</span>
            <span className="tabular-nums text-[#EBE6DF]">mango-rust</span>
          </div>
          <div className="flex justify-between text-[#9B9286]">
            <span>geometry</span>
            <span className="tabular-nums text-[#EBE6DF]">
              {client.geometry.w}×{client.geometry.h}
            </span>
          </div>
          <div className="flex justify-between text-[#9B9286]">
            <span>origin</span>
            <span className="tabular-nums text-[#EBE6DF]">
              ({client.geometry.x}, {client.geometry.y})
            </span>
          </div>
        </div>
      );
    case 'files':
    default:
      return (
        <div className="font-mono text-[11px] leading-relaxed text-[#CFC8BE] space-y-0.5 overflow-hidden select-none">
          <p className="text-[#E5A424]">rust/layout.rs</p>
          <p className="text-[#DFD8CE]">rust/layout/dwindle.rs</p>
          <p className="text-[#DFD8CE]">rust/layout/scroll.rs</p>
          <p className="text-[#9B9286]">rust/ipc/commands.rs</p>
          <p className="text-[#9B9286]">assets/config.toml</p>
        </div>
      );
  }
}

export function CompositorCanvas({
  desktop,
  onFocusClient,
  onSpawnWindow,
  onToggleFloating,
  onToggleMaximized,
  onToggleFullscreen,
  onMinimize,
  onRestoreMinimized,
  onToggleScratchpad,
  onSendToOtherMonitor,
  onCloseClient,
  onCycleFocus,
  onSwitchProportionPreset,
  onSetProportion,
  onScrollerStack,
  onDwindleToggleSplitDir,
  onDwindleToggleCurrentSplit,
  onPatchConfig,
}: CompositorCanvasProps) {
  const activeMon = desktop.getMonitor(desktop.activeMonitor) ?? desktop.monitors[0];
  const view = desktop.viewFor(activeMon.name);
  const tagIdx = view.first();
  const activeLayoutName = desktop.layoutFor(activeMon.name, tagIdx);
  const meta = layoutMeta(activeLayoutName);
  const visible = desktop.visibleClientsFor(activeMon.name);
  const focused = desktop.focusedClient(activeMon.name);
  const minimizedCount = desktop.clients.filter(
    (c) => c.minimized && c.monitor === activeMon.name,
  ).length;

  const isScroller =
    activeLayoutName === 'scroller' || activeLayoutName === 'vertical_scroller';
  const isDwindle = activeLayoutName === 'dwindle';

  const currentProportion =
    isScroller && focused
      ? desktop.getScrollerState(activeMon.name, tagIdx).getClientProportion(focused.id)
      : null;

  const currentDwindleSplitH =
    isDwindle && focused
      ? desktop.getDwindleTree(activeMon.name, tagIdx).leafCustomSplitH(focused.id)
      : null;

  // Sort render order: tiled first, then floating, then focused on top, fullscreen last
  const orderedClients = [...visible].sort((a, b) => {
    const score = (c: ClientWindow) => {
      if (c.presentation === 'fullscreen') return 40;
      if (c.floating) return focused?.id === c.id ? 30 : 20;
      if (focused?.id === c.id) return 10;
      return 0;
    };
    return score(a) - score(b);
  });

  const offscreenCount = visible.filter(
    (c) =>
      c.geometry.x + c.geometry.w <= 0 ||
      c.geometry.x >= activeMon.width ||
      c.geometry.y + c.geometry.h <= 0 ||
      c.geometry.y >= activeMon.height,
  ).length;

  return (
    <div className="flex-1 min-w-0 flex flex-col h-full overflow-hidden">
      {/* Workspace context & focused window toolbar */}
      <div className="shrink-0 border-b border-[#2A251F] bg-[#181512] px-4 py-2.5 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2 text-xs text-[#9B9286] min-w-0">
          <span className="font-mono font-medium text-[#F5F1EB] whitespace-nowrap">
            {activeMon.name}
          </span>
          <span aria-hidden="true">/</span>
          <span className="font-mono tabular-nums whitespace-nowrap">
            Tag {view.numbers().join('|')}
          </span>
          <span aria-hidden="true">/</span>
          <span className="text-[#E5A424] font-medium whitespace-nowrap">
            {meta.label} ({meta.symbol})
          </span>
          <span aria-hidden="true">·</span>
          <span className="font-mono tabular-nums whitespace-nowrap">
            {visible.length} {visible.length === 1 ? 'client' : 'clients'}
          </span>
          {offscreenCount > 0 && (
            <>
              <span aria-hidden="true">·</span>
              <span className="font-mono tabular-nums text-[#C87D55] whitespace-nowrap">
                {offscreenCount} off-edge
              </span>
            </>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => onCycleFocus(true)}
            disabled={visible.length < 2}
            aria-label="Focus previous window"
            className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#26211B] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <ChevronLeft className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Prev</span>
          </button>
          <button
            type="button"
            onClick={() => onCycleFocus(false)}
            disabled={visible.length < 2}
            aria-label="Focus next window"
            className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#26211B] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <span>Next</span>
            <ChevronRight className="w-3.5 h-3.5" aria-hidden="true" />
          </button>

          <button
            type="button"
            onClick={onToggleFloating}
            disabled={!focused}
            aria-pressed={focused?.floating ?? false}
            className={`inline-flex items-center gap-1 px-2.5 py-1 rounded border text-xs whitespace-nowrap transition-colors disabled:opacity-40 focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
              focused?.floating
                ? 'bg-[#253140] border-[#5E81AC] text-[#F5F1EB]'
                : 'bg-[#1C1814] border-[#2F2A24] text-[#CFC8BE] hover:bg-[#26211B]'
            }`}
          >
            <PictureInPicture2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Float</span>
          </button>

          <button
            type="button"
            onClick={onToggleMaximized}
            disabled={!focused}
            aria-pressed={focused?.presentation === 'maximized'}
            className={`inline-flex items-center gap-1 px-2.5 py-1 rounded border text-xs whitespace-nowrap transition-colors disabled:opacity-40 focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
              focused?.presentation === 'maximized'
                ? 'bg-[#25301E] border-[#89AA61] text-[#F5F1EB]'
                : 'bg-[#1C1814] border-[#2F2A24] text-[#CFC8BE] hover:bg-[#26211B]'
            }`}
          >
            <Maximize2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Maximize</span>
          </button>

          <button
            type="button"
            onClick={onToggleFullscreen}
            disabled={!focused}
            aria-pressed={focused?.presentation === 'fullscreen'}
            className={`inline-flex items-center gap-1 px-2.5 py-1 rounded border text-xs whitespace-nowrap transition-colors disabled:opacity-40 focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
              focused?.presentation === 'fullscreen'
                ? 'bg-[#2F261A] border-[#E5A424] text-[#F5F1EB]'
                : 'bg-[#1C1814] border-[#2F2A24] text-[#CFC8BE] hover:bg-[#26211B]'
            }`}
          >
            <Expand className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Fullscreen</span>
          </button>

          <button
            type="button"
            onClick={onToggleScratchpad}
            disabled={!focused && !desktop.clients.some((c) => c.scratchpad)}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#26211B] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Layers className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Scratchpad</span>
          </button>

          <button
            type="button"
            onClick={onMinimize}
            disabled={!focused}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#26211B] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Minimize2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Minimize</span>
          </button>

          {minimizedCount > 0 && (
            <button
              type="button"
              onClick={onRestoreMinimized}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#89AA61]/60 bg-[#232C1D] text-xs text-[#E3EED6] hover:bg-[#2C3824] whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            >
              <Eye className="w-3.5 h-3.5" aria-hidden="true" />
              <span>Restore ({minimizedCount})</span>
            </button>
          )}

          <button
            type="button"
            onClick={onSendToOtherMonitor}
            disabled={!focused}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#26211B] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Send className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Send Output</span>
          </button>

          <button
            type="button"
            onClick={() => onCloseClient()}
            disabled={!focused}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#5B2E22] bg-[#291814] text-xs text-[#E9A392] hover:bg-[#382019] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Trash2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Close</span>
          </button>
        </div>
      </div>

      {/* Contextual layout-specific controls for Scroller or Dwindle */}
      {isScroller && (
        <div className="shrink-0 border-b border-[#2A251F] bg-[#1A1612] px-4 py-2 flex flex-wrap items-center justify-between gap-2 text-xs">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium text-[#B8AFA3]">Scroller Strip</span>
            <button
              type="button"
              onClick={onSwitchProportionPreset}
              disabled={!focused}
              className="px-2.5 py-1 rounded border border-[#3A332B] bg-[#231E18] text-[#EBE6DF] hover:border-[#E5A424] disabled:opacity-40 whitespace-nowrap"
            >
              Cycle Preset{currentProportion !== null ? ` (${currentProportion.toFixed(2)})` : ''}
            </button>
            {desktop.config.scrollerProportionPreset.map((p) => (
              <button
                key={p}
                type="button"
                onClick={() => onSetProportion(p)}
                disabled={!focused}
                className="px-2 py-1 rounded border border-[#2F2A24] bg-[#181512] font-mono tabular-nums text-[#B8AFA3] hover:text-[#F5F1EB] disabled:opacity-40"
              >
                {p.toFixed(1)}
              </button>
            ))}
            {activeLayoutName === 'scroller' ? (
              <>
                <button
                  type="button"
                  onClick={() => onScrollerStack('left')}
                  disabled={!focused}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#181512] text-[#CFC8BE] hover:bg-[#24201B] disabled:opacity-40"
                >
                  <Columns2 className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Stack Left</span>
                </button>
                <button
                  type="button"
                  onClick={() => onScrollerStack('right')}
                  disabled={!focused}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#181512] text-[#CFC8BE] hover:bg-[#24201B] disabled:opacity-40"
                >
                  <Columns2 className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Stack Right</span>
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  onClick={() => onScrollerStack('up')}
                  disabled={!focused}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#181512] text-[#CFC8BE] hover:bg-[#24201B] disabled:opacity-40"
                >
                  <Rows2 className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Stack Up</span>
                </button>
                <button
                  type="button"
                  onClick={() => onScrollerStack('down')}
                  disabled={!focused}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded border border-[#2F2A24] bg-[#181512] text-[#CFC8BE] hover:bg-[#24201B] disabled:opacity-40"
                >
                  <Rows2 className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Stack Down</span>
                </button>
              </>
            )}
          </div>
          <label className="flex items-center gap-2 text-[#B8AFA3] cursor-pointer whitespace-nowrap">
            <input
              type="checkbox"
              checked={desktop.config.scrollerFocusCenter}
              onChange={(e) => onPatchConfig({ scrollerFocusCenter: e.target.checked })}
              className="accent-[#E5A424]"
            />
            <span>Focus Center</span>
          </label>
        </div>
      )}

      {isDwindle && (
        <div className="shrink-0 border-b border-[#2A251F] bg-[#1A1612] px-4 py-2 flex flex-wrap items-center justify-between gap-2 text-xs">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium text-[#B8AFA3]">Dwindle Split Tree</span>
            <button
              type="button"
              onClick={onDwindleToggleSplitDir}
              disabled={!focused}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[#3A332B] bg-[#231E18] text-[#EBE6DF] hover:border-[#E5A424] disabled:opacity-40 whitespace-nowrap"
            >
              <ArrowLeftRight className="w-3.5 h-3.5" aria-hidden="true" />
              <span>
                Next Split:{' '}
                {currentDwindleSplitH === null
                  ? 'Auto'
                  : currentDwindleSplitH
                    ? 'Horizontal'
                    : 'Vertical'}
              </span>
            </button>
            <button
              type="button"
              onClick={onDwindleToggleCurrentSplit}
              disabled={!focused}
              className="px-2.5 py-1 rounded border border-[#2F2A24] bg-[#181512] text-[#CFC8BE] hover:bg-[#24201B] disabled:opacity-40 whitespace-nowrap"
            >
              Flip Parent Split
            </button>
          </div>
          <div className="flex items-center gap-4">
            <label className="flex items-center gap-1.5 text-[#B8AFA3] cursor-pointer whitespace-nowrap">
              <input
                type="checkbox"
                checked={desktop.config.dwindleManualSplit}
                onChange={(e) => onPatchConfig({ dwindleManualSplit: e.target.checked })}
                className="accent-[#E5A424]"
              />
              <span>Manual Equal Split</span>
            </label>
            <label className="flex items-center gap-1.5 text-[#B8AFA3] cursor-pointer whitespace-nowrap">
              <input
                type="checkbox"
                checked={desktop.config.dwindlePreserveSplit}
                onChange={(e) => onPatchConfig({ dwindlePreserveSplit: e.target.checked })}
                className="accent-[#E5A424]"
              />
              <span>Preserve Split</span>
            </label>
          </div>
        </div>
      )}

      {/* Simulated Monitor Viewport */}
      <div className="flex-1 min-h-0 p-4 lg:p-6 flex flex-col items-center justify-center overflow-auto bg-[#141210]">
        <div
          data-testid="compositor-viewport"
          aria-label={`${activeMon.name} logical desktop (${activeMon.width} by ${activeMon.height})`}
          className="relative w-full max-w-[1040px] aspect-[16/10] rounded-lg border border-[#352F28] overflow-hidden shadow-2xl"
          style={{ backgroundColor: desktop.config.rootColor }}
        >
          {/* Subtle coordinate grid backdrop */}
          <div
            className="absolute inset-0 pointer-events-none opacity-15"
            style={{
              backgroundImage:
                'linear-gradient(to right, #3a332b 1px, transparent 1px), linear-gradient(to bottom, #3a332b 1px, transparent 1px)',
              backgroundSize: '64px 64px',
            }}
          />

          {orderedClients.length === 0 ? (
            <div className="absolute inset-0 flex flex-col items-center justify-center text-center p-6">
              <p className="text-base font-semibold text-[#F5F1EB]">
                Tag {view.numbers().join('|')} is empty on {activeMon.name}
              </p>
              <p className="text-xs text-[#9B9286] mt-1 max-w-sm">
                Active layout is {meta.label} ({meta.symbol}). Spawn a native Wayland client to
                inspect live Mango geometry.
              </p>
              <button
                type="button"
                onClick={onSpawnWindow}
                className="mt-4 inline-flex items-center gap-1.5 px-4 py-2 rounded-md text-xs font-semibold bg-[#E5A424] text-[#17130E] hover:bg-[#F0B43B] transition-colors focus-visible:outline-2 focus-visible:outline-[#E5A424]"
              >
                <Plus className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Spawn Window</span>
              </button>
            </div>
          ) : (
            orderedClients.map((client) => {
              const isFocused = focused?.id === client.id;
              const borderColor =
                client.presentation === 'maximized'
                  ? desktop.config.maximizedScreenColor
                  : client.scratchpad
                    ? desktop.config.scratchpadColor
                    : isFocused
                      ? desktop.config.focusColor
                      : desktop.config.borderColor;

              const leftPct = (client.geometry.x / activeMon.width) * 100;
              const topPct = (client.geometry.y / activeMon.height) * 100;
              const widthPct = (client.geometry.w / activeMon.width) * 100;
              const heightPct = (client.geometry.h / activeMon.height) * 100;

              const stateLabels: string[] = [];
              if (client.floating) stateLabels.push('Float');
              if (client.scratchpad) stateLabels.push('Scratchpad');
              if (client.presentation === 'maximized') stateLabels.push('Maximized');
              if (client.presentation === 'fullscreen') stateLabels.push('Fullscreen');
              if (client.isXwayland) stateLabels.push('X11');

              return (
                <div
                  key={client.id}
                  data-testid={`client-window-${client.id}`}
                  data-focused={isFocused ? 'true' : 'false'}
                  style={{
                    left: `${leftPct}%`,
                    top: `${topPct}%`,
                    width: `${widthPct}%`,
                    height: `${heightPct}%`,
                    borderWidth: `${Math.max(1, desktop.config.borderPx)}px`,
                    borderColor,
                    borderRadius: `${client.presentation === 'fullscreen' ? 0 : desktop.config.borderRadius}px`,
                  }}
                  className="absolute bg-[#1B1815]/95 border-solid flex flex-col overflow-hidden transition-[left,top,width,height] duration-150 ease-out shadow-lg"
                >
                  {/* Window header bar as native accessible button */}
                  <div className="shrink-0 h-8 px-2.5 border-b border-[#2D2721] bg-[#221E1A] flex items-center justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => onFocusClient(client.id)}
                      aria-label={`Focus window ${client.id} ${client.title}`}
                      className="flex-1 min-w-0 flex items-center gap-2 text-left focus-visible:outline-2 focus-visible:outline-[#E5A424] rounded"
                    >
                      <span
                        className="font-mono text-[11px] font-semibold tabular-nums shrink-0"
                        style={{ color: isFocused ? '#E5A424' : '#9B9286' }}
                      >
                        #{client.id}
                      </span>
                      <span className="text-xs font-medium text-[#F5F1EB] truncate">
                        {client.title}
                      </span>
                    </button>

                    <div className="flex items-center gap-2 shrink-0">
                      {stateLabels.length > 0 && (
                        <span className="text-[11px] text-[#B8AFA3] hidden sm:inline">
                          {stateLabels.join(' · ')}
                        </span>
                      )}
                      <span className="font-mono text-[11px] tabular-nums text-[#8B8278] hidden md:inline">
                        {client.geometry.w}×{client.geometry.h}
                      </span>
                      <button
                        type="button"
                        onClick={() => onCloseClient(client.id)}
                        aria-label={`Close window ${client.id}`}
                        className="px-1.5 py-0.5 rounded text-[11px] text-[#9B9286] hover:text-[#F2A694] hover:bg-[#33211D] focus-visible:outline-2 focus-visible:outline-[#E5A424]"
                      >
                        ×
                      </button>
                    </div>
                  </div>

                  {/* Clickable client surface */}
                  <button
                    type="button"
                    onClick={() => onFocusClient(client.id)}
                    aria-label={`Select client ${client.appid} ${client.id}`}
                    className="flex-1 min-h-0 p-1.5 sm:p-3 text-left flex flex-col justify-between bg-[#181512] hover:bg-[#1A1714] transition-colors overflow-hidden focus-visible:outline-none"
                  >
                    <div className="hidden sm:block overflow-hidden">
                      <WindowInterior client={client} />
                    </div>
                    <div className="sm:hidden font-mono text-[10px] text-[#9B9286] truncate">
                      {client.appid}
                    </div>
                    <div className="hidden sm:flex pt-2 items-center justify-between font-mono text-[11px] tabular-nums text-[#787066]">
                      <span className="truncate">
                        {client.appid} · pid {client.pid}
                      </span>
                      <span className="shrink-0 ml-2">
                        x:{client.geometry.x} y:{client.geometry.y}
                      </span>
                    </div>
                  </button>
                </div>
              );
            })
          )}
        </div>

        {/* Quiet keyboard shortcut reference below viewport */}
        <p className="mt-3 text-xs text-[#857C72] text-center">
          Shortcuts: Alt+1–9 view tag · Alt+Ctrl+1–9 combine tags · Alt+Shift+1–9 move focused ·
          Alt+J cycle focus · Alt+T tile · Alt+M monocle · Alt+Shift+Q close
        </p>
      </div>
    </div>
  );
}
