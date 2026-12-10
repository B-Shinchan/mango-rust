import { useState, type FormEvent } from 'react';
import { Bell, Play, Trash2 } from 'lucide-react';
import type { IpcExecutionResult } from '../core/ipc';

interface IpcConsoleProps {
  history: IpcExecutionResult[];
  onRunCommand: (command: string) => void;
  onClearHistory: () => void;
  onTriggerNag: () => void;
}

const QUICK_COMMANDS: Array<{ label: string; cmd: string }> = [
  { label: 'get version', cmd: 'get version' },
  { label: 'get all-monitors', cmd: 'get all-monitors' },
  { label: 'get all-clients', cmd: 'get all-clients' },
  { label: 'get all-layers', cmd: 'get all-layers' },
  { label: 'get layouts', cmd: 'get layouts' },
  { label: 'get focusing-client', cmd: 'get focusing-client' },
  { label: 'dispatch setlayout,dwindle', cmd: 'dispatch setlayout,dwindle' },
  { label: 'dispatch setlayout,scroller', cmd: 'dispatch setlayout,scroller' },
  { label: 'dispatch setlayout,center_tile', cmd: 'dispatch setlayout,center_tile' },
  { label: 'dispatch view,1|3', cmd: 'dispatch view,1|3' },
  { label: 'dispatch focusstack,next', cmd: 'dispatch focusstack,next' },
  { label: 'dispatch togglefloating', cmd: 'dispatch togglefloating' },
];

export function IpcConsole({
  history,
  onRunCommand,
  onClearHistory,
  onTriggerNag,
}: IpcConsoleProps) {
  const [input, setInput] = useState('get all-clients');

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!input.trim()) return;
    onRunCommand(input.trim());
  };

  return (
    <div className="flex-1 min-w-0 flex flex-col h-full overflow-hidden bg-[#141210]">
      <div className="shrink-0 border-b border-[#2A251F] bg-[#181512] px-6 py-4 flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-base font-semibold text-[#F5F1EB]">mmsg IPC Console</h1>
          <p className="text-xs text-[#9B9286] mt-0.5">
            Query compositor state or dispatch live actions using Mango&apos;s line protocol.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={onTriggerNag}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[#3A332B] bg-[#211D18] text-xs font-medium text-[#EBE6DF] hover:border-[#E5A424] whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Bell className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Test mangonag</span>
          </button>
          <button
            type="button"
            onClick={onClearHistory}
            disabled={history.length === 0}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[#2F2A24] bg-[#1A1714] text-xs text-[#B8AFA3] hover:text-[#F5F1EB] disabled:opacity-40 whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <Trash2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Clear Output</span>
          </button>
        </div>
      </div>

      <div className="flex-1 min-h-0 flex flex-col lg:flex-row overflow-hidden">
        {/* Quick command palette */}
        <div className="lg:w-72 shrink-0 border-b lg:border-b-0 lg:border-r border-[#2A251F] p-4 overflow-y-auto bg-[#161310]">
          <h2 className="text-xs font-semibold text-[#9B9286] mb-2.5">Quick Commands</h2>
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-1 gap-1.5">
            {QUICK_COMMANDS.map((item) => (
              <button
                key={item.cmd}
                type="button"
                onClick={() => {
                  setInput(item.cmd);
                  onRunCommand(item.cmd);
                }}
                className="w-full text-left px-3 py-2 rounded-md border border-[#2A251F] bg-[#1B1814] hover:border-[#E5A424]/70 hover:bg-[#231E18] font-mono text-xs text-[#DFD8CE] transition-colors truncate focus-visible:outline-2 focus-visible:outline-[#E5A424]"
              >
                {item.label}
              </button>
            ))}
          </div>
        </div>

        {/* Command runner and JSON transcript */}
        <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
          <form
            onSubmit={handleSubmit}
            className="shrink-0 p-4 border-b border-[#2A251F] bg-[#181512] flex items-center gap-2.5"
          >
            <label htmlFor="mmsg-input" className="font-mono text-xs text-[#E5A424] shrink-0">
              mmsg
            </label>
            <input
              id="mmsg-input"
              type="text"
              value={input}
              onChange={(e) => setInput(e.target.value)}
              placeholder="get all-clients  |  dispatch setlayout,dwindle"
              className="flex-1 min-w-0 px-3 py-2 rounded-md border border-[#322C25] bg-[#13110E] font-mono text-xs text-[#F5F1EB] placeholder:text-[#6E665C] focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            />
            <button
              type="submit"
              className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md bg-[#E5A424] text-[#17130E] text-xs font-semibold hover:bg-[#F0B43B] whitespace-nowrap shrink-0 focus-visible:outline-2 focus-visible:outline-[#E5A424]"
            >
              <Play className="w-3.5 h-3.5" aria-hidden="true" />
              <span>Run</span>
            </button>
          </form>

          <div className="flex-1 overflow-y-auto p-4 space-y-3" data-testid="ipc-output-log">
            {history.length === 0 ? (
              <div className="h-full flex flex-col items-center justify-center text-center py-12">
                <p className="text-sm font-medium text-[#DFD8CE]">No commands executed yet</p>
                <p className="text-xs text-[#8B8278] mt-1">
                  Run any <span className="font-mono">get</span> or{' '}
                  <span className="font-mono">dispatch</span> command to inspect or mutate the
                  compositor.
                </p>
              </div>
            ) : (
              history.map((entry, idx) => (
                <article
                  key={`${entry.command}-${idx}`}
                  className="rounded-md border border-[#2C2721] bg-[#191613] overflow-hidden"
                >
                  <div className="px-3 py-2 border-b border-[#27221C] bg-[#1F1B17] flex items-center justify-between gap-3 text-xs">
                    <span className="font-mono text-[#F5F1EB] truncate">
                      $ mmsg {entry.command}
                    </span>
                    <span
                      className={`font-mono shrink-0 ${
                        entry.ok ? 'text-[#89AA61]' : 'text-[#D96B52]'
                      }`}
                    >
                      {entry.ok ? (entry.mutated ? 'Applied' : 'OK') : 'Error'}
                    </span>
                  </div>
                  <pre className="p-3 font-mono text-xs leading-relaxed text-[#CFC8BE] overflow-x-auto tabular-nums">
                    {JSON.stringify(entry.response, null, 2)}
                  </pre>
                </article>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
