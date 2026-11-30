// The per-host on/off of Settings › Source control (Source control frames `host-picker-off`, `-menu`,
// `-narrow`). The service keeps the hosts that are off as one global list, `disabled_source_control_hosts`;
// a write replaces the list and the service's answer is what the rows show next.
import { useCallback, useEffect, useRef, useState } from "react";
import { queryPreferences, updatePreferences } from "../../../api/preferences";
import { toFailure } from "../../../lib/useAsync";

export const HOSTS_KEY = "disabled_source_control_hosts";

const idsOf = (value: unknown): string[] => (Array.isArray(value) ? value.filter((one): one is string => typeof one === "string") : []);

export function useHostSwitch(onChanged: () => void) {
  const revision = useRef<string | null>(null);
  const version = useRef<string | null>(null);
  const [off, setOff] = useState<string[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void queryPreferences({ scope: {}, keys: [HOSTS_KEY] }).then(
      (answer) => {
        if (!live) return;
        const row = answer.rows.find((entry) => entry.key === HOSTS_KEY);
        revision.current = row?.revision ?? null;
        version.current = answer.catalog.version;
        setOff(idsOf(row?.value));
      },
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, []);
  const turn = useCallback(
    async (id: string, on: boolean) => {
      if (revision.current === null || version.current === null) return;
      const next = on ? off.filter((one) => one !== id) : [...new Set([...off, id])];
      setBusy(id);
      setFailed(null);
      try {
        const answer = await updatePreferences({
          scope: {},
          membership_version: version.current,
          if_match: { [HOSTS_KEY]: revision.current },
          edits: { [HOSTS_KEY]: { op: "set", value: next } },
        });
        const row = answer.rows.find((entry) => entry.key === HOSTS_KEY);
        revision.current = row?.revision ?? revision.current;
        version.current = answer.catalog.version;
        setOff(idsOf(row?.value ?? next));
        onChanged();
      } catch (error) {
        setFailed(toFailure(error).message);
      } finally {
        setBusy(null);
      }
    },
    [off, onChanged],
  );
  return { off, busy, failed, turn, ready: revision.current !== null };
}
