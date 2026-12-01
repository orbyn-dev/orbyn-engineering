// The per-host on/off of Settings › Source control (Source control frames `host-picker-off`, `-menu`,
// `-narrow`). The service keeps the hosts that are off as one global list, `disabled_source_control_hosts`;
// a write replaces the list and the service's answer is what the rows show next.
import { useCallback, useEffect, useRef, useState } from "react";
import { queryPreferences, updatePreferences } from "../../../api/preferences";
import { ApiFailure } from "../../../api/client";
import { toFailure } from "../../../lib/useAsync";

export const HOSTS_KEY = "disabled_source_control_hosts";

const idsOf = (value: unknown): string[] => (Array.isArray(value) ? value.filter((one): one is string => typeof one === "string") : []);

export function useHostSwitch(onChanged: () => void) {
  const revision = useRef<string | null>(null);
  const version = useRef<string | null>(null);
  const alive = useRef(true);
  const [off, setOff] = useState<string[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  // One read of the list: it replaces the revision, the catalog version and the rows, and answers the list.
  const load = useCallback(async (): Promise<string[]> => {
    const answer = await queryPreferences({ scope: {}, keys: [HOSTS_KEY] });
    const row = answer.rows.find((entry) => entry.key === HOSTS_KEY);
    const ids = idsOf(row?.value);
    revision.current = row?.revision ?? null;
    version.current = answer.catalog.version;
    if (alive.current) {
      setOff(ids);
      setLoaded(revision.current !== null);
    }
    return ids;
  }, []);
  useEffect(() => {
    alive.current = true;
    load().catch((error: unknown) => {
      if (alive.current) setFailed(toFailure(error).message);
    });
    return () => {
      alive.current = false;
    };
  }, [load]);
  const turn = useCallback(
    async (id: string, on: boolean) => {
      const listFor = (base: string[]) => (on ? base.filter((one) => one !== id) : [...new Set([...base, id])]);
      const write = async (next: string[]) => {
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
      };
      setBusy(id);
      setFailed(null);
      try {
        let base = off;
        // A failed first read left no revision: read again before writing.
        if (revision.current === null || version.current === null) base = await load();
        try {
          await write(listFor(base));
        } catch (error) {
          if (!(error instanceof ApiFailure) || error.code !== "settings_conflict") throw error;
          // Someone else changed the list: take theirs, then write once more on top of it.
          await write(listFor(await load()));
        }
      } catch (error) {
        setFailed(toFailure(error).message);
      } finally {
        setBusy(null);
      }
    },
    [off, onChanged, load],
  );
  return { off, busy, failed, turn, ready: loaded };
}
