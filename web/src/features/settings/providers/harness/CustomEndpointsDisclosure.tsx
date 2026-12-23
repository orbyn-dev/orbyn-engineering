import { useEffect, useState } from "react";
import { listHarnessProfiles, type ManagedProviderProfile } from "../../../../api/endpoints/harness";
import { HarnessConnectionsSection } from "./HarnessConnectionsSection";

/** Compact disclosure on Settings -> Providers shown only when custom harness endpoints exist. */
export function CustomEndpointsDisclosure({ offline = false }: { offline?: boolean }) {
  const [profiles, setProfiles] = useState<ManagedProviderProfile[] | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    let active = true;
    listHarnessProfiles(controller.signal)
      .then((response) => {
        if (active && !controller.signal.aborted) setProfiles(response.profiles);
      })
      .catch(() => {
        if (active && !controller.signal.aborted) setProfiles([]);
      });
    return () => {
      active = false;
      controller.abort();
    };
  }, []);

  if (!profiles || profiles.length === 0) return null;

  return (
    <details className="pw-disclosure" data-section="custom-endpoints">
      <summary>Custom endpoints ({profiles.length})</summary>
      <HarnessConnectionsSection
        offline={offline}
        embedded
        initialProfiles={profiles}
        onProfilesChange={setProfiles}
      />
    </details>
  );
}
