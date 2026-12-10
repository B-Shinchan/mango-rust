import { Monitor, X } from 'lucide-react';
import { DesktopEngine } from '../core/desktop';
import { LAYOUT_LIST, layoutMeta } from '../core/layout';
import { TagSet } from '../core/tags';
import type { LayoutConfig, LayoutName } from '../core/types';

interface SidebarProps {
  desktop: DesktopEngine;
  multiTagMode: boolean;
  onToggleMultiTagMode: () => void;
  onSelectMonitor: (name: string) => void;
  onClickTag: (tagIndex: number, forceToggle: boolean) => void;
  onMoveFocusedToTag: (tagIndex: number) => void;
  onSelectLayout: (layout: LayoutName) => void;
  onUpdateMasterFactor: (val: number) => void;
  onChangeMasterCount: (delta: number) => void;
  onPatchConfig: (patch: Partial<LayoutConfig>) => void;
  mobileOpen: boolean;
  onCloseMobile: () => void;
}

export function Sidebar({
  desktop,
  multiTagMode,
  onToggleMultiTagMode,
  onSelectMonitor,
  onClickTag,
  onMoveFocusedToTag,
  onSelectLayout,
  onUpdateMasterFactor,
  onChangeMasterCount,
  onPatchConfig,
  mobileOpen,
  onCloseMobile,
}: SidebarProps) {
  const activeMon = desktop.activeMonitor;
  const activeView = desktop.viewFor(activeMon);
  const activeTagIdx = activeView.first();
  const activeLayout = desktop.layoutFor(activeMon, activeTagIdx);
  const mfact = desktop.masterFactorFor(activeMon, activeTagIdx);
  const nmaster = desktop.masterCountFor(activeMon, activeTagIdx);
  const focused = desktop.focusedClient(activeMon);

  const sidebarBody = (
    <div className="flex flex-col h-full overflow-y-auto px-4 py-4 space-y-6 text-sm">
      {/* Monitors */}
      <section aria-labelledby="sidebar-monitors">
        <div className="flex items-center justify-between mb-2">
          <h2 id="sidebar-monitors" className="text-xs font-semibold text-[#9B9286]">
            Monitors
          </h2>
          <span className="text-xs font-mono tabular-nums text-[#787066]">
            {desktop.monitors.length} outputs
          </span>
        </div>
        <div className="space-y-1.5">
          {desktop.monitors.map((mon) => {
            const isSelected = mon.name === activeMon;
            const monLayout = layoutMeta(desktop.activeLayoutFor(mon.name));
            const visCount = desktop.visibleClientsFor(mon.name).length;
            return (
              <button
                key={mon.name}
                type="button"
                onClick={() => onSelectMonitor(mon.name)}
                aria-pressed={isSelected}
                className={`w-full flex items-center justify-between px-3 py-2 rounded-md border text-left transition-colors focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
                  isSelected
                    ? 'bg-[#26211B] border-[#E5A424]/70 text-[#F5F1EB]'
                    : 'bg-[#1A1714] border-[#2C2721] text-[#B8AFA3] hover:border-[#423A31] hover:text-[#EBE6DF]'
                }`}
              >
                <span className="flex items-center gap-2 min-w-0">
                  <Monitor className="w-3.5 h-3.5 shrink-0 text-[#9B9286]" aria-hidden="true" />
                  <span className="font-mono text-xs truncate">{mon.name}</span>
                </span>
                <span className="font-mono text-xs tabular-nums text-[#9B9286] shrink-0 ml-2">
                  {monLayout.symbol} · {visCount}
                </span>
              </button>
            );
          })}
        </div>
      </section>

      <hr className="border-[#2A251F]" />

      {/* Tags */}
      <section aria-labelledby="sidebar-tags">
        <div className="flex items-center justify-between mb-2">
          <h2 id="sidebar-tags" className="text-xs font-semibold text-[#9B9286]">
            Tags ({activeView.numbers().join('|')})
          </h2>
          <button
            type="button"
            onClick={onToggleMultiTagMode}
            aria-pressed={multiTagMode}
            className={`px-2 py-0.5 rounded text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
              multiTagMode
                ? 'bg-[#E5A424] text-[#17130E]'
                : 'bg-[#24201B] text-[#B8AFA3] hover:text-[#F5F1EB]'
            }`}
          >
            {multiTagMode ? 'Multi-Tag On' : 'Combine Tags'}
          </button>
        </div>

        <div className="grid grid-cols-3 gap-1.5">
          {Array.from({ length: desktop.config.tagCount }, (_, idx) => {
            const tag = TagSet.single(idx);
            const isActive = activeView.intersects(tag);
            const isPrimary = idx === activeTagIdx;
            const count = desktop.clientCountForTag(activeMon, idx);
            const sym = layoutMeta(desktop.layoutFor(activeMon, idx)).symbol;
            return (
              <button
                key={idx}
                type="button"
                onClick={(e) => onClickTag(idx, multiTagMode || e.ctrlKey || e.metaKey)}
                aria-label={`View Tag ${idx + 1} (${count} windows, ${sym})`}
                aria-pressed={isActive}
                className={`flex flex-col items-start px-2.5 py-1.5 rounded-md border transition-colors focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
                  isPrimary
                    ? 'bg-[#2A2319] border-[#E5A424] text-[#F5F1EB]'
                    : isActive
                      ? 'bg-[#24201B] border-[#9B7A3B] text-[#EBE6DF]'
                      : 'bg-[#191613] border-[#2A251F] text-[#9B9286] hover:border-[#423A31] hover:text-[#DFD8CE]'
                }`}
              >
                <div className="w-full flex items-center justify-between font-mono text-xs tabular-nums">
                  <span className="font-semibold">{idx + 1}</span>
                  <span className="text-[11px] opacity-75">{sym}</span>
                </div>
                <span className="text-[11px] font-mono tabular-nums text-[#7F776D] mt-0.5">
                  {count === 0 ? 'empty' : `${count} win`}
                </span>
              </button>
            );
          })}
        </div>

        {focused && (
          <div className="mt-2.5 flex items-center justify-between gap-2 text-xs text-[#9B9286]">
            <label htmlFor="move-to-tag-select" className="shrink-0">
              Move focused:
            </label>
            <select
              id="move-to-tag-select"
              value=""
              onChange={(e) => {
                const idx = Number.parseInt(e.target.value, 10);
                if (Number.isInteger(idx)) onMoveFocusedToTag(idx);
              }}
              className="flex-1 bg-[#1A1714] border border-[#2F2A24] rounded px-2 py-1 text-xs text-[#EBE6DF] font-mono focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            >
              <option value="" disabled>
                Send #{focused.id} to tag…
              </option>
              {Array.from({ length: desktop.config.tagCount }, (_, idx) => (
                <option key={idx} value={idx}>
                  Tag {idx + 1}
                </option>
              ))}
            </select>
          </div>
        )}
      </section>

      <hr className="border-[#2A251F]" />

      {/* 14 Layouts */}
      <section aria-labelledby="sidebar-layouts">
        <div className="flex items-center justify-between mb-2">
          <h2 id="sidebar-layouts" className="text-xs font-semibold text-[#9B9286]">
            Layouts
          </h2>
          <span className="text-xs font-mono tabular-nums text-[#787066]">
            {LAYOUT_LIST.length} modes
          </span>
        </div>
        <div className="grid grid-cols-2 gap-1.5">
          {LAYOUT_LIST.map((layout) => {
            const isSelected = layout.name === activeLayout;
            return (
              <button
                key={layout.name}
                type="button"
                onClick={() => onSelectLayout(layout.name)}
                aria-pressed={isSelected}
                className={`flex items-center justify-between px-2.5 py-1.5 rounded-md border text-xs transition-colors whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
                  isSelected
                    ? 'bg-[#2A2319] border-[#E5A424] text-[#F5F1EB] font-medium'
                    : 'bg-[#191613] border-[#2A251F] text-[#B8AFA3] hover:border-[#423A31] hover:text-[#F5F1EB]'
                }`}
              >
                <span className="truncate">{layout.label}</span>
                <span className="font-mono text-[11px] text-[#9B9286] ml-1.5 shrink-0">
                  {layout.symbol}
                </span>
              </button>
            );
          })}
        </div>
      </section>

      <hr className="border-[#2A251F]" />

      {/* Quick Geometry Controls */}
      <section aria-labelledby="sidebar-geometry" className="space-y-3 pb-4">
        <h2 id="sidebar-geometry" className="text-xs font-semibold text-[#9B9286]">
          Layout Geometry
        </h2>

        <div>
          <div className="flex items-center justify-between text-xs mb-1">
            <label htmlFor="mfact-slider" className="text-[#B8AFA3]">
              Master Factor
            </label>
            <span className="font-mono tabular-nums text-[#EBE6DF]">
              {Math.round(mfact * 100)}%
            </span>
          </div>
          <input
            id="mfact-slider"
            type="range"
            min={0.1}
            max={0.9}
            step={0.05}
            value={mfact}
            onChange={(e) => onUpdateMasterFactor(Number.parseFloat(e.target.value))}
            className="w-full accent-[#E5A424] cursor-pointer"
          />
        </div>

        <div className="flex items-center justify-between text-xs">
          <span className="text-[#B8AFA3]">Master Count</span>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => onChangeMasterCount(-1)}
              aria-label="Decrease master count"
              className="w-7 h-7 rounded border border-[#2F2A24] bg-[#1A1714] hover:bg-[#26211B] font-mono text-sm focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            >
              -
            </button>
            <span className="w-7 text-center font-mono tabular-nums text-[#F5F1EB]">
              {nmaster}
            </span>
            <button
              type="button"
              onClick={() => onChangeMasterCount(1)}
              aria-label="Increase master count"
              className="w-7 h-7 rounded border border-[#2F2A24] bg-[#1A1714] hover:bg-[#26211B] font-mono text-sm focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            >
              +
            </button>
          </div>
        </div>

        <div>
          <div className="flex items-center justify-between text-xs mb-1">
            <label htmlFor="inner-gap-slider" className="text-[#B8AFA3]">
              Inner Gap
            </label>
            <span className="font-mono tabular-nums text-[#EBE6DF]">
              {desktop.config.gapInnerHorizontal}px
            </span>
          </div>
          <input
            id="inner-gap-slider"
            type="range"
            min={0}
            max={36}
            step={1}
            value={desktop.config.gapInnerHorizontal}
            onChange={(e) => {
              const v = Number.parseInt(e.target.value, 10);
              onPatchConfig({ gapInnerHorizontal: v, gapInnerVertical: v });
            }}
            className="w-full accent-[#E5A424] cursor-pointer"
          />
        </div>

        <div>
          <div className="flex items-center justify-between text-xs mb-1">
            <label htmlFor="outer-gap-slider" className="text-[#B8AFA3]">
              Outer Gap
            </label>
            <span className="font-mono tabular-nums text-[#EBE6DF]">
              {desktop.config.gapOuterHorizontal}px
            </span>
          </div>
          <input
            id="outer-gap-slider"
            type="range"
            min={0}
            max={48}
            step={2}
            value={desktop.config.gapOuterHorizontal}
            onChange={(e) => {
              const v = Number.parseInt(e.target.value, 10);
              onPatchConfig({ gapOuterHorizontal: v, gapOuterVertical: v });
            }}
            className="w-full accent-[#E5A424] cursor-pointer"
          />
        </div>

        <div className="flex items-center justify-between pt-1">
          <label htmlFor="smart-gaps-check" className="text-xs text-[#B8AFA3] cursor-pointer">
            Smart Gaps (single)
          </label>
          <input
            id="smart-gaps-check"
            type="checkbox"
            checked={desktop.config.smartGaps}
            onChange={(e) => onPatchConfig({ smartGaps: e.target.checked })}
            className="w-4 h-4 accent-[#E5A424] cursor-pointer"
          />
        </div>

        <div className="flex items-center justify-between">
          <label htmlFor="monocle-gap-check" className="text-xs text-[#B8AFA3] cursor-pointer">
            Monocle No Gap
          </label>
          <input
            id="monocle-gap-check"
            type="checkbox"
            checked={desktop.config.monocleNoGap}
            onChange={(e) => onPatchConfig({ monocleNoGap: e.target.checked })}
            className="w-4 h-4 accent-[#E5A424] cursor-pointer"
          />
        </div>
      </section>
    </div>
  );

  return (
    <>
      {/* Desktop sidebar */}
      <aside
        aria-label="Compositor controls"
        className="hidden lg:block w-[272px] shrink-0 border-r border-[#2F2A24] bg-[#161310]"
      >
        {sidebarBody}
      </aside>

      {/* Mobile slide-over drawer */}
      {mobileOpen && (
        <div className="fixed inset-0 z-40 lg:hidden flex">
          <div
            className="fixed inset-0 bg-black/60"
            onClick={onCloseMobile}
            aria-hidden="true"
          />
          <aside
            aria-label="Compositor controls"
            className="relative z-50 w-72 max-w-[85vw] bg-[#161310] border-r border-[#2F2A24] flex flex-col h-full"
          >
            <div className="h-12 px-4 border-b border-[#2F2A24] flex items-center justify-between shrink-0">
              <span className="text-sm font-semibold text-[#F5F1EB]">Controls</span>
              <button
                type="button"
                onClick={onCloseMobile}
                aria-label="Close workspace controls"
                className="p-1.5 rounded text-[#9B9286] hover:text-[#F5F1EB] hover:bg-[#24201B]"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <div className="flex-1 overflow-hidden">{sidebarBody}</div>
          </aside>
        </div>
      )}
    </>
  );
}
