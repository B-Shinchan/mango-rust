import { Menu, Plus } from 'lucide-react';

export type WorkspaceTab = 'compositor' | 'ipc' | 'config';

interface TopBarProps {
  activeTab: WorkspaceTab;
  onSelectTab: (tab: WorkspaceTab) => void;
  onSpawnWindow: () => void;
  onToggleSidebar: () => void;
}

const NAV_ITEMS: Array<{ id: WorkspaceTab; label: string; mobileLabel?: string }> = [
  { id: 'compositor', label: 'Compositor' },
  { id: 'ipc', label: 'mmsg IPC', mobileLabel: 'IPC' },
  { id: 'config', label: 'Config' },
];

export function TopBar({
  activeTab,
  onSelectTab,
  onSpawnWindow,
  onToggleSidebar,
}: TopBarProps) {
  return (
    <header className="h-12 shrink-0 border-b border-[#2F2A24] bg-[#181512] px-3 sm:px-6 flex items-center justify-between gap-2 sm:gap-8">
      {/* Zone 1: Single-line brand wordmark */}
      <div className="flex items-center gap-1.5 sm:gap-2 shrink-0">
        <button
          type="button"
          onClick={onToggleSidebar}
          aria-label="Toggle workspace controls"
          className="lg:hidden p-1.5 -ml-1 rounded-md text-[#B8AFA3] hover:text-[#F5F1EB] hover:bg-[#26211C] focus-visible:outline-2 focus-visible:outline-[#E5A424]"
        >
          <Menu className="w-5 h-5" />
        </button>
        <a
          href="#compositor"
          onClick={(e) => {
            e.preventDefault();
            onSelectTab('compositor');
          }}
          className="flex items-center gap-1.5 sm:gap-2 text-sm sm:text-base font-semibold tracking-tight text-[#F5F1EB] whitespace-nowrap shrink-0 focus-visible:outline-2 focus-visible:outline-[#E5A424] rounded"
        >
          <img
            src="/mango.svg"
            alt=""
            className="w-5 h-5 shrink-0"
            referrerPolicy="no-referrer"
          />
          <span>Mango</span>
        </a>
      </div>

      {/* Zone 2: Clean single-line navigation links */}
      <nav aria-label="Workspace views" className="flex items-center gap-3.5 sm:gap-6 h-full">
        {NAV_ITEMS.map((item) => {
          const isActive = activeTab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectTab(item.id)}
              aria-current={isActive ? 'page' : undefined}
              className={`relative h-full flex items-center text-xs sm:text-sm font-medium whitespace-nowrap shrink-0 transition-colors focus-visible:outline-2 focus-visible:outline-[#E5A424] ${
                isActive
                  ? 'text-[#F5F1EB]'
                  : 'text-[#9B9286] hover:text-[#DFD8CE]'
              }`}
            >
              {item.mobileLabel ? (
                <>
                  <span className="sm:hidden">{item.mobileLabel}</span>
                  <span className="hidden sm:inline">{item.label}</span>
                </>
              ) : (
                item.label
              )}
              {isActive && (
                <span className="absolute bottom-0 left-0 right-0 h-0.5 bg-[#E5A424]" />
              )}
            </button>
          );
        })}
      </nav>

      {/* Zone 3: Single primary action */}
      <div className="shrink-0">
        <button
          type="button"
          onClick={onSpawnWindow}
          aria-label="Spawn Window"
          title="Spawn Window"
          className="inline-flex items-center justify-center gap-1.5 px-2 sm:px-3.5 py-1.5 rounded-md text-xs font-semibold bg-[#E5A424] text-[#17130E] hover:bg-[#F0B43B] active:bg-[#D49419] transition-colors whitespace-nowrap shrink-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[#E5A424]"
        >
          <Plus className="w-4 h-4 sm:w-3.5 sm:h-3.5" aria-hidden="true" />
          <span className="hidden sm:inline">Spawn Window</span>
        </button>
      </div>
    </header>
  );
}
