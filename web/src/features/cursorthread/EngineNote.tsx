import { unmanagedNoticeText } from "../../product/engines/unmanaged";
import { DRow } from "../../product/ui/DetailRows";
import { ProviderLogo, type ProviderIdentity } from "../../product/ui/ProviderLogo";
import { useEngineNotice } from "./api";

/**
 * The Engine row of the thread's Details, for every engine: its name, and the model under it. An engine the service has a notice
 * for adds that notice instead, in small type, once the thread's project has answered it. A note, not a button.
 */
export function EngineNote({
  projectId,
  engine,
  engineName,
  engineIdentity,
  modelName,
}: {
  projectId: string;
  engine: string;
  engineName: string;
  engineIdentity?: ProviderIdentity | null;
  modelName?: string | null;
}) {
  const notice = useEngineNotice(projectId, engine);
  const sub = notice?.acknowledged ? unmanagedNoticeText(engine, engineName) : (modelName ?? null);
  return (
    <DRow
      icon={<ProviderLogo engine={engineIdentity ?? { id: engine, name: engineName }} size={16} decorative />}
      label="Engine"
      value={engineName}
      sub={sub}
      subWrap={notice?.acknowledged === true}
    />
  );
}
