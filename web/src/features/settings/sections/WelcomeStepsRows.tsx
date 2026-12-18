import { Button } from "../../../ui/controls";
import { reopenWelcome, useWelcomeProgress } from "../../../product/state/welcomeSteps";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

/** Welcome row at the top of General: reopen unfinished onboarding steps where they were left. */
export function WelcomeStepsRows() {
  const { steps, next } = useWelcomeProgress();
  const open = steps.filter((step) => !step.done);
  if (open.length === 0) return null;
  const names = (list: typeof steps) => (list.length < 2 ? list : [{ title: list.slice(0, -1).map((step) => step.title).join(", ") }, list[list.length - 1]!]).map((step) => step.title).join(" and ");
  return (
    <SettingGroup>
      <SettingRow
        title={settingsLabel("general-welcome-steps")}
        description={`${open.length === 1 ? "One step is" : open.length === 2 ? "Two steps are" : "Three steps are"} unfinished: ${names(open)}.`}
      >
        <Button small onClick={() => reopenWelcome(next?.at ?? null)}>
          {next ? "Continue where I left off" : "Open the steps"}
        </Button>
      </SettingRow>
    </SettingGroup>
  );
}
