import { useEffect, useState } from 'react';
import { Plus } from 'lucide-react';
import { JsonEditor } from '../../../../components/JsonEditor';
import { Button, Field, Select } from '../../../../components/ui';
import { NumberInput, SubSection, ToggleRow } from '../../editors';
import {
  arrLen,
  asNumber,
  asOptionalNumber,
  asRecord,
  asString,
  type PluginDefinition,
  type PluginFormProps,
} from '../types';

const EMPTY_BOT_RULE_TEMPLATE = {
  id: 'custom-headless-rule',
  score: 40,
  when: {
    is_tls: null,
    http_version_in: null,
    method_in: null,
    tls_version_in: null,
    tls_alpn_in: null,
    tls_alpn_not: null,
    tls_has_sni: null,
    tls_has_grease: null,
    tls_has_cert_compress: null,
    tls_has_alps: null,
    tls_cipher_bucket_in: null,
    tls_ext_bucket_in: null,
    wire_pseudo_order_in: null,
    wire_pseudo_order_not_in: null,
    wire_odd_settings: null,
    wire_no_rfc7540_priorities: null,
    wire_init_window_in: null,
    wire_conn_window_in: null,
    ua_family_in: ['curl', 'python-requests'],
    ua_family_not_in: null,
    ua_min_major: null,
    ua_max_major: null,
    headers_present: null,
    headers_absent: null,
    ja4_in: null,
    ja4_not_in: null,
  },
};

function BotDetectionForm({ config, onChange }: PluginFormProps) {
  const mode = asString(config.mode, 'monitor');
  const preset = asString(config.preset, 'balanced_browser');
  const thresholds = asRecord(config.thresholds);
  const delayScore = asOptionalNumber(thresholds.delay_score);
  const minDelayMs = asOptionalNumber(thresholds.min_delay_ms);
  const maxDelayMs = asOptionalNumber(thresholds.max_delay_ms);
  const blockScore = asOptionalNumber(thresholds.block_score);
  const delayEnabled = delayScore !== undefined;

  const hasEscalation = Boolean(config.escalation && typeof config.escalation === 'object');
  const escalation = asRecord(config.escalation);
  const rules = Array.isArray(config.rules) ? config.rules : [];

  const [rulesText, setRulesText] = useState(() => JSON.stringify(rules, null, 2));
  const [rulesErr, setRulesErr] = useState<string | null>(null);

  useEffect(() => {
    setRulesText(JSON.stringify(rules, null, 2));
    setRulesErr(null);
  }, [config.rules]);

  const patch = (next: Partial<Record<string, unknown>>) => onChange({ ...config, ...next });

  const patchThresholds = (next: Partial<Record<string, unknown>>) => {
    patch({
      thresholds: {
        delay_score: delayScore ?? null,
        min_delay_ms: minDelayMs ?? null,
        max_delay_ms: maxDelayMs ?? null,
        block_score: blockScore ?? null,
        ...next,
      },
    });
  };

  const toggleDelay = (enabled: boolean) => {
    if (enabled) {
      patchThresholds({ delay_score: 40, min_delay_ms: 150, max_delay_ms: 800 });
    } else {
      onChange({
        ...config,
        thresholds: {
          delay_score: null,
          min_delay_ms: null,
          max_delay_ms: null,
          block_score: blockScore ?? 80,
        },
        escalation: null,
      });
    }
  };

  const toggleEscalation = (enabled: boolean) => {
    if (enabled) {
      const nextThresholds = delayEnabled
        ? {
            delay_score: delayScore ?? 40,
            min_delay_ms: minDelayMs ?? 150,
            max_delay_ms: maxDelayMs ?? 800,
            block_score: blockScore ?? 80,
          }
        : {
            delay_score: 40,
            min_delay_ms: 150,
            max_delay_ms: 800,
            block_score: blockScore ?? 80,
          };
      patch({
        thresholds: nextThresholds,
        escalation: {
          window_secs: 300,
          decay_secs: 60,
          max_entries: 65536,
          strike_block_threshold: 5,
        },
      });
    } else {
      patch({ escalation: null });
    }
  };

  const insertSampleRule = () => {
    const existingIds = new Set(rules.map((r) => asString(asRecord(r).id)));
    let idx = rules.length + 1;
    let id = `custom-headless-rule-${idx}`;
    while (existingIds.has(id)) {
      idx += 1;
      id = `custom-headless-rule-${idx}`;
    }
    const nextRule = { ...structuredClone(EMPTY_BOT_RULE_TEMPLATE), id };
    patch({ rules: [...rules, nextRule] });
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Field label="Enforcement Mode" required>
          <Select value={mode} onChange={(e) => patch({ mode: e.target.value })}>
            <option value="monitor">monitor — Score & tag without blocking</option>
            <option value="enforce">enforce — Delay / block suspected bots</option>
          </Select>
        </Field>
        <Field label="Built-In Rule Preset" required>
          <Select value={preset} onChange={(e) => patch({ preset: e.target.value })}>
            <option value="balanced_browser">balanced_browser — Standard web traffic</option>
            <option value="strict_browser">strict_browser — Strict TLS/H2 browser checks</option>
            <option value="none">none — Custom rules only</option>
          </Select>
        </Field>
      </div>

      <SubSection
        title="Scoring Thresholds"
        description="At least one of Delay (tarpit) or Block score must be active; delay_score must be < block_score."
      >
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Field label="Block Score" hint="1 – 100 (leave blank to disable blocking)">
            <NumberInput
              value={blockScore}
              min={1}
              max={100}
              placeholder="80"
              onChange={(v) => patchThresholds({ block_score: v ?? null })}
            />
          </Field>
          <ToggleRow
            label="Enable Tarpit Delay"
            hint="Inject artificial latency for medium-risk scores"
            checked={delayEnabled}
            onChange={toggleDelay}
          />
        </div>

        {delayEnabled && (
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <Field label="Delay Score" hint="1 – 100, < block_score" required>
              <NumberInput
                value={delayScore}
                min={1}
                max={100}
                onChange={(v) => patchThresholds({ delay_score: v ?? 40 })}
              />
            </Field>
            <Field label="Min Delay (ms)" hint="1 – 10,000" required>
              <NumberInput
                value={minDelayMs}
                min={1}
                max={10000}
                onChange={(v) => patchThresholds({ min_delay_ms: v ?? 150 })}
              />
            </Field>
            <Field label="Max Delay (ms)" hint=">= min_delay_ms, <= 10,000" required>
              <NumberInput
                value={maxDelayMs}
                min={1}
                max={10000}
                onChange={(v) => patchThresholds({ max_delay_ms: v ?? 800 })}
              />
            </Field>
          </div>
        )}
      </SubSection>

      <SubSection
        title="Repeat-Offender Escalation"
        description="Optional strike tracker escalating repeated delayed clients to hard blocks."
      >
        <ToggleRow
          label="Enable Escalation Tracker"
          hint="Requires Tarpit Delay to be enabled"
          checked={hasEscalation}
          onChange={toggleEscalation}
        />
        {hasEscalation && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <Field label="Window (secs)" hint="1 – 3,600" required>
              <NumberInput
                value={asNumber(escalation.window_secs, 300)}
                min={1}
                max={3600}
                onChange={(v) => patch({ escalation: { ...escalation, window_secs: v ?? 300 } })}
              />
            </Field>
            <Field label="Decay (secs)" hint="1 – window_secs" required>
              <NumberInput
                value={asNumber(escalation.decay_secs, 60)}
                min={1}
                max={asNumber(escalation.window_secs, 300)}
                onChange={(v) => patch({ escalation: { ...escalation, decay_secs: v ?? 60 } })}
              />
            </Field>
            <Field label="Max Entries" hint="256 – 1,048,576" required>
              <NumberInput
                value={asNumber(escalation.max_entries, 65536)}
                min={256}
                max={1048576}
                onChange={(v) => patch({ escalation: { ...escalation, max_entries: v ?? 65536 } })}
              />
            </Field>
            <Field label="Strike Block Threshold" hint="1 – 15 (blank = no hard block)">
              <NumberInput
                value={asOptionalNumber(escalation.strike_block_threshold)}
                min={1}
                max={15}
                onChange={(v) =>
                  patch({ escalation: { ...escalation, strike_block_threshold: v ?? null } })
                }
              />
            </Field>
          </div>
        )}
      </SubSection>

      <SubSection
        title={`Custom Scoring Rules (${rules.length})`}
        description="Optional custom BotRuleConfig array (overrides preset rules with matching id; all 26 `when` keys required)."
        actions={
          <Button type="button" size="sm" onClick={insertSampleRule}>
            <Plus className="w-3.5 h-3.5" /> Insert Rule Template
          </Button>
        }
      >
        <JsonEditor
          label="Custom Rules (JSON array)"
          value={rulesText}
          onChange={(nextText) => {
            setRulesText(nextText);
            try {
              const parsed = JSON.parse(nextText);
              if (!Array.isArray(parsed)) throw new Error('rules must be a JSON array');
              setRulesErr(null);
              patch({ rules: parsed });
            } catch (e) {
              setRulesErr(e instanceof Error ? e.message : 'Invalid JSON');
            }
          }}
          rows={8}
        />
        {rulesErr && <div className="text-[11px] text-rose-600 dark:text-[#FF7383] mono">{rulesErr}</div>}
      </SubSection>
    </div>
  );
}

export const botDetectionPlugin: PluginDefinition = {
  kind: 'bot_detection',
  name: 'Bot Detection',
  phase: 'pre_upstream',
  category: 'Security',
  description: 'Multi-signal TLS/HTTP2/UA heuristic bot scoring, tarpit delay, and strike escalation',
  defaultId: 'edge-bot-detect',
  defaultConfig: {
    mode: 'monitor',
    preset: 'balanced_browser',
    thresholds: {
      delay_score: 40,
      min_delay_ms: 150,
      max_delay_ms: 800,
      block_score: 80,
    },
    escalation: null,
    rules: [],
  },
  summarize: (c) =>
    `${asString(c.mode, 'monitor')} · ${asString(c.preset, 'balanced_browser')}${arrLen(c.rules) ? ` · +${arrLen(c.rules)} rules` : ''}`,
  Form: BotDetectionForm,
};
