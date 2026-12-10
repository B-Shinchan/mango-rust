import { useCallback, useEffect, useRef, useState } from 'react';
import { CompositorCanvas } from './components/CompositorCanvas';
import { ConfigEditor } from './components/ConfigEditor';
import { IpcConsole } from './components/IpcConsole';
import { MangonagToast } from './components/MangonagToast';
import { Sidebar } from './components/Sidebar';
import { TopBar, type WorkspaceTab } from './components/TopBar';
import { parseMangoConfig, serializeMangoToml, type ConfigParseResult } from './core/config';
import { DesktopEngine } from './core/desktop';
import { executeMmsgCommand, type IpcExecutionResult } from './core/ipc';
import type { StackDirection } from './core/scroll';
import { TagSet } from './core/tags';
import {
  DEFAULT_LAYOUT_CONFIG,
  type LayoutConfig,
  type LayoutName,
  type MangoNotification,
} from './core/types';

export function App() {
  const [desktop, setDesktop] = useState<DesktopEngine>(() => DesktopEngine.createDemo());
  const [activeTab, setActiveTab] = useState<WorkspaceTab>('compositor');
  const [multiTagMode, setMultiTagMode] = useState(false);
  const [mobileSidebarOpen, setMobileSidebarOpen] = useState(false);

  const [configText, setConfigText] = useState<string>(() =>
    serializeMangoToml(DEFAULT_LAYOUT_CONFIG),
  );
  const [lastConfigResult, setLastConfigResult] = useState<ConfigParseResult>(() =>
    parseMangoConfig(serializeMangoToml(DEFAULT_LAYOUT_CONFIG)),
  );
  const [ipcHistory, setIpcHistory] = useState<IpcExecutionResult[]>(() => {
    const initialDesktop = DesktopEngine.createDemo();
    return [executeMmsgCommand(initialDesktop, 'get all-monitors')];
  });

  const [notification, setNotification] = useState<MangoNotification | null>(null);
  const notifTimerRef = useRef<number | null>(null);
  const notifIdRef = useRef(1);

  const pushNotification = useCallback(
    (message: string, type: MangoNotification['type'] = 'info', timeoutMs = 3000) => {
      if (notifTimerRef.current !== null) {
        window.clearTimeout(notifTimerRef.current);
      }
      const id = notifIdRef.current++;
      setNotification({ id, message, type, timeoutMs });
      notifTimerRef.current = window.setTimeout(() => {
        setNotification((cur) => (cur?.id === id ? null : cur));
      }, timeoutMs);
    },
    [],
  );

  const mutateDesktop = useCallback((fn: (eng: DesktopEngine) => void) => {
    setDesktop((prev) => {
      const next = prev.clone();
      fn(next);
      return next;
    });
  }, []);

  const handleSpawnWindow = useCallback(() => {
    const next = desktop.clone();
    const win = next.spawnWindow();
    setDesktop(next);
    if (activeTab !== 'compositor') {
      setActiveTab('compositor');
    }
    pushNotification(`Spawned ${win.title}`, 'info', 2200);
  }, [activeTab, desktop, pushNotification]);

  const handleSelectMonitor = useCallback(
    (name: string) => {
      mutateDesktop((eng) => eng.focusMonitor(name));
    },
    [mutateDesktop],
  );

  const handleClickTag = useCallback(
    (tagIndex: number, forceToggle: boolean) => {
      mutateDesktop((eng) => eng.setView(TagSet.single(tagIndex), forceToggle));
    },
    [mutateDesktop],
  );

  const handleMoveFocusedToTag = useCallback(
    (tagIndex: number) => {
      mutateDesktop((eng) => eng.retagFocused(TagSet.single(tagIndex), false, true));
    },
    [mutateDesktop],
  );

  const handleSelectLayout = useCallback(
    (layout: LayoutName) => {
      mutateDesktop((eng) => eng.setLayout(layout));
    },
    [mutateDesktop],
  );

  const handleUpdateMasterFactor = useCallback(
    (val: number) => {
      mutateDesktop((eng) => eng.setMasterFactor(val));
    },
    [mutateDesktop],
  );

  const handleChangeMasterCount = useCallback(
    (delta: number) => {
      mutateDesktop((eng) => eng.changeMasterCount(delta));
    },
    [mutateDesktop],
  );

  const handlePatchConfig = useCallback(
    (patch: Partial<LayoutConfig>) => {
      const next = desktop.clone();
      const updatedCfg: LayoutConfig = { ...next.config, ...patch };
      next.applyConfig(updatedCfg);
      const serialized = serializeMangoToml(updatedCfg);
      setDesktop(next);
      setConfigText(serialized);
      setLastConfigResult(parseMangoConfig(serialized));
    },
    [desktop],
  );

  const handleRunIpc = useCallback(
    (command: string) => {
      const next = desktop.clone();
      const res = executeMmsgCommand(next, command);
      if (res.mutated) {
        setDesktop(next);
      }
      setIpcHistory((hist) => [res, ...hist].slice(0, 30));
    },
    [desktop],
  );

  const handleValidateAndApplyConfig = useCallback(
    (text: string) => {
      const parsed = parseMangoConfig(text);
      const errCount = parsed.diagnostics.filter((d) => d.severity === 'error').length;
      if (errCount > 0) {
        pushNotification(
          `Config validation failed with ${errCount} error${errCount === 1 ? '' : 's'}.`,
          'error',
          3500,
        );
        return;
      }
      setLastConfigResult(parsed);
      mutateDesktop((eng) => eng.applyConfig(parsed.config));
      pushNotification(
        `Applied ${parsed.appliedKeys.length} Mango config options.`,
        'info',
        2600,
      );
    },
    [mutateDesktop, pushNotification],
  );

  const handleResetConfigDefaults = useCallback(() => {
    const serialized = serializeMangoToml(DEFAULT_LAYOUT_CONFIG);
    const parsed = parseMangoConfig(serialized);
    setConfigText(serialized);
    setLastConfigResult(parsed);
    mutateDesktop((eng) => eng.applyConfig(DEFAULT_LAYOUT_CONFIG));
    pushNotification('Restored Mango 0.19.13 default configuration.', 'info', 2400);
  }, [mutateDesktop, pushNotification]);

  // Keyboard shortcuts matching Mango README.md
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT')
      ) {
        return;
      }
      if (!e.altKey) return;

      const digit = /^[1-9]$/.test(e.key) ? Number.parseInt(e.key, 10) : null;
      if (digit !== null) {
        e.preventDefault();
        const idx = digit - 1;
        if (e.ctrlKey && e.shiftKey) {
          mutateDesktop((eng) => eng.retagFocused(TagSet.single(idx), true, false));
        } else if (e.shiftKey) {
          mutateDesktop((eng) => eng.retagFocused(TagSet.single(idx), false, true));
        } else if (e.ctrlKey) {
          mutateDesktop((eng) => eng.setView(TagSet.single(idx), true));
        } else {
          mutateDesktop((eng) => eng.setView(TagSet.single(idx), false));
        }
        return;
      }

      const key = e.key.toLowerCase();
      if (key === 'j') {
        e.preventDefault();
        mutateDesktop((eng) => eng.cycleFocus(false));
      } else if (key === 'k') {
        e.preventDefault();
        mutateDesktop((eng) => eng.cycleFocus(true));
      } else if (key === 't') {
        e.preventDefault();
        mutateDesktop((eng) => eng.setLayout('tile'));
      } else if (key === 'm') {
        e.preventDefault();
        mutateDesktop((eng) => eng.setLayout('monocle'));
      } else if (key === 'q' && e.shiftKey) {
        e.preventDefault();
        mutateDesktop((eng) => eng.closeClient());
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [mutateDesktop]);

  return (
    <div className="h-screen w-screen flex flex-col overflow-hidden bg-[#141210] text-[#EBE6DF]">
      <TopBar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        onSpawnWindow={handleSpawnWindow}
        onToggleSidebar={() => setMobileSidebarOpen((v) => !v)}
      />

      <div className="flex-1 min-h-0 flex overflow-hidden">
        <Sidebar
          desktop={desktop}
          multiTagMode={multiTagMode}
          onToggleMultiTagMode={() => setMultiTagMode((v) => !v)}
          onSelectMonitor={handleSelectMonitor}
          onClickTag={handleClickTag}
          onMoveFocusedToTag={handleMoveFocusedToTag}
          onSelectLayout={handleSelectLayout}
          onUpdateMasterFactor={handleUpdateMasterFactor}
          onChangeMasterCount={handleChangeMasterCount}
          onPatchConfig={handlePatchConfig}
          mobileOpen={mobileSidebarOpen}
          onCloseMobile={() => setMobileSidebarOpen(false)}
        />

        <main className="flex-1 min-w-0 flex flex-col overflow-hidden">
          {activeTab === 'compositor' && (
            <CompositorCanvas
              desktop={desktop}
              onFocusClient={(id) => mutateDesktop((eng) => eng.focusClient(id))}
              onSpawnWindow={handleSpawnWindow}
              onToggleFloating={() => mutateDesktop((eng) => eng.toggleFloating())}
              onToggleMaximized={() => mutateDesktop((eng) => eng.togglePresentation('maximized'))}
              onToggleFullscreen={() => mutateDesktop((eng) => eng.togglePresentation('fullscreen'))}
              onMinimize={() => mutateDesktop((eng) => eng.minimizeFocused())}
              onRestoreMinimized={() => mutateDesktop((eng) => eng.restoreMinimized())}
              onToggleScratchpad={() => mutateDesktop((eng) => eng.toggleScratchpad())}
              onSendToOtherMonitor={() => mutateDesktop((eng) => eng.sendToMonitor('next', false))}
              onCloseClient={(id) => mutateDesktop((eng) => eng.closeClient(id))}
              onCycleFocus={(backwards) => mutateDesktop((eng) => eng.cycleFocus(backwards))}
              onSwitchProportionPreset={() => mutateDesktop((eng) => eng.switchProportionPreset())}
              onSetProportion={(p) => mutateDesktop((eng) => eng.setProportion(p))}
              onScrollerStack={(dir: StackDirection) =>
                mutateDesktop((eng) => eng.scrollerStack(dir))
              }
              onDwindleToggleSplitDir={() =>
                mutateDesktop((eng) => eng.dwindleSetSplitDirection('toggle'))
              }
              onDwindleToggleCurrentSplit={() =>
                mutateDesktop((eng) => eng.dwindleToggleCurrentSplit())
              }
              onPatchConfig={handlePatchConfig}
            />
          )}

          {activeTab === 'ipc' && (
            <IpcConsole
              history={ipcHistory}
              onRunCommand={handleRunIpc}
              onClearHistory={() => setIpcHistory([])}
              onTriggerNag={() =>
                pushNotification(
                  `Mango is running on ${desktop.activeMonitor} (${desktop.visibleClientsFor().length} visible clients)`,
                  'info',
                  2800,
                )
              }
            />
          )}

          {activeTab === 'config' && (
            <ConfigEditor
              sourceText={configText}
              onChangeSource={setConfigText}
              lastResult={lastConfigResult}
              onValidateAndApply={handleValidateAndApplyConfig}
              onResetDefaults={handleResetConfigDefaults}
            />
          )}
        </main>
      </div>

      <MangonagToast notification={notification} onDismiss={() => setNotification(null)} />
    </div>
  );
}
export default App;
