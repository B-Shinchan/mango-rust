import { CheckCircle2, RotateCcw } from 'lucide-react';
import { parseMangoConfig, serializeMangoToml, type ConfigParseResult } from '../core/config';
import { DEFAULT_LAYOUT_CONFIG } from '../core/types';

interface ConfigEditorProps {
  sourceText: string;
  onChangeSource: (next: string) => void;
  lastResult: ConfigParseResult;
  onValidateAndApply: (text: string) => void;
  onResetDefaults: () => void;
}

const CONF_PRESET = `# Mango .conf syntax example
gap_inner_horizontal = 8
gap_inner_vertical = 8
gap_outer_horizontal = 16
gap_outer_vertical = 16
smart_gaps = 1
default_master_factor = 0.60
default_master_count = 1
tag_num = 9
tag_carousel = 1
dwindle_split_ratio = 0.55
scroller_default_proportion = 0.75
tagrule = id:1,layout_name:tile
tagrule = id:2,layout_name:dwindle
tagrule = id:3,layout_name:scroller
`;

const ZERO_GAP_PRESET = `[global]
gap_inner_horizontal = 0
gap_inner_vertical = 0
gap_outer_horizontal = 0
gap_outer_vertical = 0
smart_gaps = 1
monocle_no_gap = 1
default_master_factor = 0.50
default_master_count = 1
border_px = 2
border_radius = 0
`;

export function ConfigEditor({
  sourceText,
  onChangeSource,
  lastResult,
  onValidateAndApply,
  onResetDefaults,
}: ConfigEditorProps) {
  const livePreview = parseMangoConfig(sourceText);
  const errors = livePreview.diagnostics.filter((d) => d.severity === 'error');
  const deferred = livePreview.diagnostics.filter((d) => d.severity === 'deferred');

  return (
    <div className="flex-1 min-w-0 flex flex-col h-full overflow-hidden bg-[#141210]">
      <div className="shrink-0 border-b border-[#2A251F] bg-[#181512] px-6 py-4 flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-base font-semibold text-[#F5F1EB]">
            Configuration Editor & Validator
          </h1>
          <p className="text-xs text-[#9B9286] mt-0.5">
            Validate Mango <span className="font-mono">.toml</span> or{' '}
            <span className="font-mono">.conf</span> syntax (mirroring{' '}
            <span className="font-mono">mango -p</span>) and apply directly to the compositor.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => onChangeSource(serializeMangoToml(DEFAULT_LAYOUT_CONFIG))}
            className="px-2.5 py-1.5 rounded-md border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#25201B] whitespace-nowrap"
          >
            Default TOML
          </button>
          <button
            type="button"
            onClick={() => onChangeSource(CONF_PRESET)}
            className="px-2.5 py-1.5 rounded-md border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#25201B] whitespace-nowrap"
          >
            Classic .conf
          </button>
          <button
            type="button"
            onClick={() => onChangeSource(ZERO_GAP_PRESET)}
            className="px-2.5 py-1.5 rounded-md border border-[#2F2A24] bg-[#1C1814] text-xs text-[#CFC8BE] hover:bg-[#25201B] whitespace-nowrap"
          >
            Zero-Gap
          </button>
          <button
            type="button"
            onClick={onResetDefaults}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[#2F2A24] bg-[#1A1714] text-xs text-[#B8AFA3] hover:text-[#F5F1EB] whitespace-nowrap"
          >
            <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Reset</span>
          </button>
          <button
            type="button"
            onClick={() => onValidateAndApply(sourceText)}
            className="inline-flex items-center gap-1.5 px-4 py-1.5 rounded-md bg-[#E5A424] text-[#17130E] text-xs font-semibold hover:bg-[#F0B43B] whitespace-nowrap focus-visible:outline-2 focus-visible:outline-[#E5A424]"
          >
            <CheckCircle2 className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Validate & Apply</span>
          </button>
        </div>
      </div>

      <div className="flex-1 min-h-0 flex flex-col lg:flex-row overflow-hidden">
        {/* Editor pane */}
        <div className="flex-1 min-w-0 flex flex-col border-b lg:border-b-0 lg:border-r border-[#2A251F]">
          <div className="px-4 py-2 border-b border-[#27221C] bg-[#1A1612] flex items-center justify-between text-xs text-[#9B9286]">
            <label htmlFor="mango-config-textarea" className="font-mono">
              ~/.config/mango/config.{livePreview.format}
            </label>
            <span className="font-mono tabular-nums">
              {sourceText.split(/\r?\n/).length} lines · {livePreview.format.toUpperCase()}
            </span>
          </div>
          <textarea
            id="mango-config-textarea"
            value={sourceText}
            onChange={(e) => onChangeSource(e.target.value)}
            spellCheck={false}
            className="flex-1 w-full p-4 bg-[#12100E] font-mono text-xs leading-6 text-[#EBE6DF] resize-none focus:outline-none"
          />
        </div>

        {/* Diagnostics pane */}
        <div className="lg:w-96 shrink-0 flex flex-col overflow-hidden bg-[#161310]">
          <div className="px-4 py-3 border-b border-[#27221C] grid grid-cols-3 gap-2 text-center">
            <div>
              <div className="font-mono text-lg font-semibold tabular-nums text-[#89AA61]">
                {livePreview.appliedKeys.length}
              </div>
              <div className="text-[11px] text-[#9B9286]">Applied</div>
            </div>
            <div>
              <div className="font-mono text-lg font-semibold tabular-nums text-[#E5A424]">
                {deferred.length}
              </div>
              <div className="text-[11px] text-[#9B9286]">Deferred</div>
            </div>
            <div>
              <div
                data-testid="config-error-count"
                className={`font-mono text-lg font-semibold tabular-nums ${
                  errors.length > 0 ? 'text-[#D96B52]' : 'text-[#EBE6DF]'
                }`}
              >
                {errors.length}
              </div>
              <div className="text-[11px] text-[#9B9286]">Errors</div>
            </div>
          </div>

          <div className="flex-1 overflow-y-auto p-4 space-y-2.5">
            {livePreview.diagnostics.length === 0 ? (
              <div className="rounded-md border border-[#2F3B26] bg-[#1A2116] p-3 text-xs text-[#CDE0B8]">
                <p className="font-semibold">Configuration valid</p>
                <p className="text-[#9AB580] mt-1">
                  All {livePreview.appliedKeys.length} recognized keys and{' '}
                  {livePreview.config.tagRules.length} tag rules passed schema validation.
                </p>
              </div>
            ) : (
              livePreview.diagnostics.map((diag, idx) => (
                <div
                  key={`${diag.line}-${diag.key}-${idx}`}
                  className={`rounded-md border p-3 text-xs ${
                    diag.severity === 'error'
                      ? 'border-[#5B2E22] bg-[#261612] text-[#F1B7A8]'
                      : 'border-[#3C3323] bg-[#211C15] text-[#DFC99B]'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                    <span className="font-semibold">
                      {diag.severity === 'error' ? 'Error' : 'Deferred'} · line {diag.line}
                    </span>
                    <span className="opacity-80 truncate">{diag.key}</span>
                  </div>
                  <p className="mt-1 leading-relaxed">{diag.message}</p>
                </div>
              ))
            )}

            <div className="pt-3 border-t border-[#27221C] text-xs text-[#8B8278] space-y-1 font-mono tabular-nums">
              <div className="text-[#B8AFA3] font-sans font-medium mb-1">
                Last Applied Snapshot
              </div>
              <div>
                gaps: inner {lastResult.config.gapInnerHorizontal}px / outer{' '}
                {lastResult.config.gapOuterHorizontal}px
              </div>
              <div>
                master: factor {lastResult.config.defaultMasterFactor.toFixed(2)} · count{' '}
                {lastResult.config.defaultMasterCount}
              </div>
              <div>
                tags: {lastResult.config.tagCount} · smart_gaps{' '}
                {lastResult.config.smartGaps ? 'on' : 'off'}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
