<script lang="ts">
  import {
    BkAlert,
    BkField,
    BkInput,
    BkSelect,
    BkSwitch,
    BkTextarea,
  } from '@bkpsdm/ui-kit-svelte';
  import type { JsonSchemaObject, JsonSchemaProperty } from './types.js';

  const FORBIDDEN_SECRET_KEYS = new Set([
    'client_secret',
    'password',
    'passphrase',
    'aes_key',
    'token',
    'access_token',
    'refresh_token',
    'authorization',
    'api_key',
    'secret',
    'secret_ciphertext',
    'secret_hash',
  ]);

  interface Props {
    schema: JsonSchemaObject | null | undefined;
    values?: Record<string, unknown>;
    errors?: Record<string, string | undefined>;
    disabled?: boolean;
    idPrefix?: string;
    onchange?: (values: Record<string, unknown>) => void;
    class?: string;
  }

  let {
    schema,
    values = $bindable<Record<string, unknown>>({}),
    errors = {},
    disabled = false,
    idPrefix = 'schema-field',
    onchange,
    class: className = '',
  }: Props = $props();

  let jsonDrafts = $state<Record<string, string>>({});
  let jsonParseErrors = $state<Record<string, string>>({});

  const entries = $derived.by(() => {
    const props = schema?.properties ?? {};
    return Object.entries(props).filter(
      ([key, prop]) => !FORBIDDEN_SECRET_KEYS.has(key.toLowerCase()) && !prop?.writeOnly,
    );
  });

  const requiredSet = $derived(new Set(schema?.required ?? []));

  // Isi nilai default dari schema bila field belum ada di `values`.
  $effect(() => {
    if (!schema?.properties) return;
    let changed = false;
    const next = { ...values };
    for (const [key, prop] of entries) {
      if (next[key] === undefined && prop.default !== undefined) {
        next[key] = prop.default;
        changed = true;
      }
    }
    if (changed) {
      values = next;
      onchange?.(next);
    }
  });

  function formatLabel(key: string, prop: JsonSchemaProperty): string {
    if (prop.title && prop.title.trim()) return prop.title;
    return key
      .split('_')
      .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
      .join(' ');
  }

  function buildHint(prop: JsonSchemaProperty): string | null {
    const hints: string[] = [];
    if (prop.description) hints.push(prop.description);
    if (prop.minimum !== undefined && prop.maximum !== undefined) {
      hints.push(`Rentang nilai ${prop.minimum}–${prop.maximum}.`);
    } else if (prop.minimum !== undefined) {
      hints.push(`Minimal ${prop.minimum}.`);
    } else if (prop.maximum !== undefined) {
      hints.push(`Maksimal ${prop.maximum}.`);
    }
    if (prop.default !== undefined) {
      hints.push(`Default: ${String(prop.default)}`);
    }
    return hints.length > 0 ? hints.join(' ') : null;
  }

  function setValue(key: string, val: unknown) {
    const next = { ...values, [key]: val };
    values = next;
    onchange?.(next);
  }

  function readString(key: string, prop: JsonSchemaProperty): string {
    const raw = values[key] ?? prop.default ?? '';
    return raw === null || raw === undefined ? '' : String(raw);
  }

  function readBoolean(key: string, prop: JsonSchemaProperty): boolean {
    const raw = values[key] ?? prop.default ?? false;
    return Boolean(raw);
  }

  function readJsonText(key: string, prop: JsonSchemaProperty): string {
    if (jsonDrafts[key] !== undefined) return jsonDrafts[key];
    const raw = values[key] ?? prop.default;
    if (raw === undefined || raw === null) return '';
    if (typeof raw === 'string') return raw;
    try {
      return JSON.stringify(raw, null, 2);
    } catch {
      return '';
    }
  }

  function handleJsonChange(key: string, text: string) {
    jsonDrafts = { ...jsonDrafts, [key]: text };
    const trimmed = text.trim();
    if (!trimmed) {
      const nextErr = { ...jsonParseErrors };
      delete nextErr[key];
      jsonParseErrors = nextErr;
      setValue(key, undefined);
      return;
    }
    try {
      const parsed = JSON.parse(trimmed);
      const nextErr = { ...jsonParseErrors };
      delete nextErr[key];
      jsonParseErrors = nextErr;
      setValue(key, parsed);
    } catch {
      jsonParseErrors = { ...jsonParseErrors, [key]: 'Format JSON tidak valid.' };
    }
  }
</script>

{#if entries.length === 0}
  <BkAlert type="info" title="Tidak ada konfigurasi tambahan">
    Adapter ini tidak memerlukan parameter konfigurasi non-rahasia tambahan.
  </BkAlert>
{:else}
  <div class={['bk-schema-form', className].filter(Boolean).join(' ')}>
    {#each entries as [key, prop] (key)}
      {@const fieldId = `${idPrefix}-${key}`}
      {@const required = requiredSet.has(key)}
      {@const fieldError = errors[key] ?? jsonParseErrors[key] ?? null}
      {@const label = formatLabel(key, prop)}
      {@const hint = buildHint(prop)}
      {@const isDisabled = disabled || Boolean(prop.readOnly)}

      {#if prop.type === 'boolean'}
        <BkField {label} {hint} error={fieldError} {required} forId={fieldId}>
          <BkSwitch
            id={fieldId}
            checked={readBoolean(key, prop)}
            disabled={isDisabled}
            label={readBoolean(key, prop) ? 'Aktif' : 'Nonaktif'}
            onchange={(e) => setValue(key, (e.currentTarget as HTMLInputElement).checked)}
          />
        </BkField>
      {:else if Array.isArray(prop.enum) && prop.enum.length > 0}
        <BkField {label} {hint} error={fieldError} {required} forId={fieldId}>
          <BkSelect
            id={fieldId}
            value={readString(key, prop)}
            options={prop.enum.map((opt) => ({ value: String(opt), label: String(opt) }))}
            placeholder="Pilih opsi…"
            invalid={Boolean(fieldError)}
            disabled={isDisabled}
            onchange={(e) => setValue(key, (e.currentTarget as HTMLSelectElement).value)}
          />
        </BkField>
      {:else if prop.type === 'integer' || prop.type === 'number'}
        <BkField {label} {hint} error={fieldError} {required} forId={fieldId}>
          <BkInput
            id={fieldId}
            type="number"
            value={readString(key, prop)}
            min={prop.minimum}
            max={prop.maximum}
            step={prop.type === 'integer' ? 1 : 'any'}
            placeholder={prop.placeholder ?? (prop.default !== undefined ? String(prop.default) : '')}
            invalid={Boolean(fieldError)}
            disabled={isDisabled}
            class="bk-mono"
            oninput={(e) => {
              const raw = (e.currentTarget as HTMLInputElement).value.trim();
              if (raw === '') {
                setValue(key, undefined);
              } else {
                const parsed = prop.type === 'integer' ? parseInt(raw, 10) : Number(raw);
                setValue(key, Number.isFinite(parsed) ? parsed : raw);
              }
            }}
          />
        </BkField>
      {:else if prop.type === 'object' || prop.type === 'array' || prop.format === 'textarea'}
        <BkField {label} {hint} error={fieldError} {required} forId={fieldId}>
          <BkTextarea
            id={fieldId}
            value={prop.format === 'textarea' ? readString(key, prop) : readJsonText(key, prop)}
            rows={4}
            placeholder={prop.placeholder ?? (prop.type === 'object' ? '{}' : '[]')}
            invalid={Boolean(fieldError)}
            disabled={isDisabled}
            class="bk-mono"
            oninput={(e) => {
              const txt = (e.currentTarget as HTMLTextAreaElement).value;
              if (prop.format === 'textarea') {
                setValue(key, txt);
              } else {
                handleJsonChange(key, txt);
              }
            }}
          />
        </BkField>
      {:else}
        <BkField {label} {hint} error={fieldError} {required} forId={fieldId}>
          <BkInput
            id={fieldId}
            type={prop.format === 'uri' ? 'url' : prop.format === 'email' ? 'email' : 'text'}
            value={readString(key, prop)}
            placeholder={prop.placeholder ?? (prop.default !== undefined ? String(prop.default) : '')}
            invalid={Boolean(fieldError)}
            disabled={isDisabled}
            class={prop.format === 'uri' ? 'bk-mono' : ''}
            oninput={(e) => setValue(key, (e.currentTarget as HTMLInputElement).value)}
          />
        </BkField>
      {/if}
    {/each}
  </div>
{/if}
