import { navigate } from "../../../../product/state/route";
import { Button } from "../../../../ui/controls";
import { EntryRow } from "../../shared/EntryRow";

/**
 * The Independent oracle row of Settings › Crew (`settings-crew`): opens `#/settings/crew/oracle`.
 * Opening sends and reads nothing; the page reads on its own.
 */
export function OracleEntry() {
  return (
    <EntryRow
      id="oracle-entry-title"
      title="Independent oracle"
      action={
        <Button small onClick={() => navigate({ name: "settings", section: "crew", crewPage: "oracle" })}>
          Open Independent oracle
        </Button>
      }
    >
      Who writes the answer key (an engine other than the builder) and whether a mutation gate checks that the key can catch a break.
    </EntryRow>
  );
}
