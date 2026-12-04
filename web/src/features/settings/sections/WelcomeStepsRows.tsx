import { Check } from "lucide-react";
import { Button } from "../../../ui/controls";
import { reopenWelcome, useWelcomeProgress } from "../../../product/state/welcomeSteps";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

/** The two welcome rows at the top of General: reopen the steps where they were left, and what is finished. */
export function WelcomeStepsRows() {
  const { steps, next } = useWelcomeProgress();
  const open = steps.filter((step) => !step.done);
  const finished = steps.filter((step) => step.done);
  const names = (list: typeof steps) => (list.length < 2 ? list : [{ title: list.slice(0, -1).map((step) => step.title).join(", ") }, list[list.length - 1]!]).map((step) => step.title).join(" and ");
  return (
    <SettingGroup>
      <SettingRow
        title={settingsLabel("general-welcome-steps")}
        description={
          open.length === 0
            ? "Every step is finished."
            : `${open.length === 1 ? "One step is" : open.length === 2 ? "Two steps are" : "Three steps are"} unfinished: ${names(open)}.`
        }
      >
        <Button small onClick={() => reopenWelcome(next?.at ?? null)}>
          {next ? "Continue where I left off" : "Open the steps"}
        </Button>
      </SettingRow>
      {finished.length === 0 ? null : (
        <SettingRow title="Finished steps" description={finished.map((step) => step.title).join(", ")}>
          <Check size={14} aria-label="Finished" role="img" />
        </SettingRow>
      )}
    </SettingGroup>
  );
}
