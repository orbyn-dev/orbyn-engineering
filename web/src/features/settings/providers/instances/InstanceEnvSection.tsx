import { Plus, X } from "lucide-react";
import { NativeButton } from "../../../../ui/native";
import { isSecretLikeEnvKey, validEnvKey } from "../providerInstanceData";

export type EnvPair = { key: string; value: string };

/** Returns the first validation error across non-empty environment rows, or null if valid. */
export function envRowError(row: EnvPair, all: readonly EnvPair[], index: number): string | null {
  const key = row.key.trim();
  if (key === "" && row.value === "") return null;
  if (key === "") return "Enter a variable name.";
  if (isSecretLikeEnvKey(key)) return "Secret-like keys belong in Secret keys below.";
  if (!validEnvKey(key)) return "Use letters, digits, and underscores (starting with a letter or _).";
  if (all.some((other, otherIndex) => otherIndex !== index && other.key.trim() === key)) {
    return "Duplicate environment variable name.";
  }
  return null;
}

export function envRowsValid(rows: readonly EnvPair[]): boolean {
  return rows.every((row, index) => envRowError(row, rows, index) === null);
}

export function envRowsToRecord(rows: readonly EnvPair[]): Record<string, string> | undefined {
  const entries = rows
    .map((row) => [row.key.trim(), row.value] as const)
    .filter(([key]) => key !== "");
  return entries.length > 0 ? Object.fromEntries(entries) : undefined;
}

export function recordToEnvRows(env?: Record<string, string>): EnvPair[] {
  if (!env) return [];
  return Object.entries(env)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([key, value]) => ({ key, value }));
}

export function InstanceEnvSection({
  rows,
  onChange,
  disabled,
}: {
  rows: EnvPair[];
  onChange(next: EnvPair[]): void;
  disabled?: boolean;
}) {
  const update = (index: number, patch: Partial<EnvPair>) => {
    onChange(rows.map((row, i) => (i === index ? { ...row, ...patch } : row)));
  };
  const remove = (index: number) => {
    onChange(rows.filter((_, i) => i !== index));
  };
  const add = () => {
    onChange([...rows, { key: "", value: "" }]);
  };

  return (
    <section className="inst-section" aria-label="Environment variables">
      <div className="inst-section-head">
        <div>
          <span className="inst-section-title">Environment variables</span>
          <small className="inst-section-hint">Non-secret KEY=VALUE pairs passed on launch. Store tokens and API keys in Secret keys below.</small>
        </div>
        <NativeButton
          size="sm"
          variant="ghost"
          icon={<Plus size={13} aria-hidden />}
          disabled={disabled}
          onClick={add}
        >
          Add variable
        </NativeButton>
      </div>
      {rows.length > 0 ? (
        <div className="inst-env-list">
          {rows.map((row, index) => {
            const problem = envRowError(row, rows, index);
            return (
              <div key={index} className={problem ? "inst-env-item error" : "inst-env-item"}>
                <div className="inst-env-row">
                  <input
                    className="mono"
                    placeholder="KEY"
                    aria-label={`Environment key ${index + 1}`}
                    aria-invalid={problem ? true : undefined}
                    value={row.key}
                    spellCheck={false}
                    disabled={disabled}
                    onChange={(event) => update(index, { key: event.target.value })}
                  />
                  <input
                    className="mono"
                    placeholder="value"
                    aria-label={`Environment value ${index + 1}`}
                    value={row.value}
                    spellCheck={false}
                    disabled={disabled}
                    onChange={(event) => update(index, { value: event.target.value })}
                  />
                  <button
                    type="button"
                    className="inst-icon-btn"
                    aria-label={`Remove variable ${row.key.trim() || index + 1}`}
                    disabled={disabled}
                    onClick={() => remove(index)}
                  >
                    <X size={14} aria-hidden />
                  </button>
                </div>
                {problem ? <small className="inst-err" role="alert">{problem}</small> : null}
              </div>
            );
          })}
        </div>
      ) : null}
    </section>
  );
}
