import { useCallback, useEffect, useRef, useState } from "react";
import { listHarnessProfiles, type ManagedProviderProfile } from "../../../../api/endpoints/harness";
import { NativeButton } from "../../../../ui/native";
import { SettingsBanner } from "../../rows/SettingsBanner";
import { HarnessConnectionsSection } from "./HarnessConnectionsSection";
import { formatHarnessError } from "./harnessPresets";

/** Compact disclosure on Settings -> Providers shown when custom endpoints exist or fail to load. */
export function CustomEndpointsDisclosure({ offline = false }: { offline?: boolean }) {
  const [profiles, setProfiles] = useState<ManagedProviderProfile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const detailsRef = useRef<HTMLDetailsElement | null>(null);
  const restoreFocusRef = useRef(false);
  const mountedRef = useRef(true);
  const countRef = useRef(0);

  const load = useCallback(async (signal?: AbortSignal) => {
    setError(null);
    try {
      const response = await listHarnessProfiles(signal);
      if (mountedRef.current && !signal?.aborted) {
        countRef.current = response.profiles.length;
        setProfiles(response.profiles);
      }
    } catch (failure) {
      if (mountedRef.current && !signal?.aborted) {
        setError(formatHarnessError(failure));
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    const controller = new AbortController();
    void load(controller.signal);
    return () => {
      mountedRef.current = false;
      controller.abort();
    };
  }, [load]);

  const handleProfilesChange = useCallback((next: ManagedProviderProfile[]) => {
    const prevCount = countRef.current;
    countRef.current = next.length;
    const active = document.activeElement;
    const focusInside = Boolean(detailsRef.current && active instanceof Node && detailsRef.current.contains(active));
    if (prevCount > 0 && next.length === 0 && (focusInside || active === document.body)) {
      restoreFocusRef.current = true;
    }
    setProfiles(next);
  }, []);

  useEffect(() => {
    if (!restoreFocusRef.current || (profiles && profiles.length > 0)) return;
    restoreFocusRef.current = false;
    const buttons = [...document.querySelectorAll<HTMLElement>(".providers-view button")];
    const target =
      buttons.find((button) => button.textContent?.trim() === "Add provider")
      ?? document.querySelector<HTMLElement>("[data-pw-index-actions] button")
      ?? buttons[0]
      ?? document.querySelector<HTMLElement>(".settings-main h1, .settings-main h2");
    target?.focus();
  }, [profiles]);

  if (error && (!profiles || profiles.length === 0)) {
    return (
      <SettingsBanner
        tone="err"
        actions={<NativeButton size="sm" type="button" onClick={() => void load()}>Retry</NativeButton>}
      >
        Couldn’t load custom endpoints. {error}
      </SettingsBanner>
    );
  }

  if (!profiles || profiles.length === 0) return null;

  return (
    <details ref={detailsRef} className="pw-disclosure" data-section="custom-endpoints">
      <summary>Custom endpoints ({profiles.length})</summary>
      <HarnessConnectionsSection
        offline={offline}
        embedded
        initialProfiles={profiles}
        onProfilesChange={handleProfilesChange}
      />
    </details>
  );
}
