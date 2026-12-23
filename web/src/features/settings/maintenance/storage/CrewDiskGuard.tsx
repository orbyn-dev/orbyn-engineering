import { useEffect, useState } from "react";
import { NativeButton } from "../../../../ui/native";
import { ScopedRows } from "../../rows/ScopedPreferenceRows";
import { useSettingsScope } from "../../rows/SettingsScopeContext";
import { settingsLabel } from "../../settingsSearch";

const title = settingsLabel("maintenance-crew-free-disk-space");

function DiskFloor({ value, save }: { value: unknown; save(next: number): void }) {
  // The service treats a legacy zero as the 5 GB default.
  const current = typeof value === "number" && value > 0 ? value : 5;
  const [draft, setDraft] = useState(String(current));
  useEffect(() => { setDraft(String(current)); }, [current]);
  const gb = Number(draft);
  const valid = Number.isInteger(gb) && gb >= 1 && gb <= 500;
  return <form className="unit-field" aria-label={title} onSubmit={event => {
    event.preventDefault();
    if (valid && gb !== current) save(gb);
  }}>
    <input type="number" aria-label={title} min={1} max={500} step={1} required
      value={draft} onChange={event => setDraft(event.target.value)} aria-invalid={!valid} />
    <span className="t3">GB</span>
    <NativeButton type="submit" size="sm" disabled={!valid || gb === current}>Save</NativeButton>
  </form>;
}

export function CrewDiskGuard() {
  const scope = useSettingsScope();
  if (!scope || scope.error || scope.loading || scope.catalog?.selection.kind !== "all_projects") return null;
  return <ScopedRows query={scope.query} groups={[{ title: "Storage", rows: [{
    key: "crew_min_free_gb", title,
    description: "Crew pauses new runs and worktrees below this amount of free space on this device. Enter 1 to 500 whole GB.",
    render: (value, save) => <DiskFloor value={value} save={save} />,
  }] }]} />;
}
