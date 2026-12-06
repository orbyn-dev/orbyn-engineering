// Settings › Crew › Autopilot by area › Thresholds (Crew Designs v39, frame `autonomy-thresholds`): the breaker's constants, read-only, each Proposed.
import { ChevronLeft, Info } from "lucide-react";
import { useAsync } from "../../../../lib/useAsync";
import { navigate, useRoute } from "../../../../product/state/route";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { crewApi } from "./api";
import { plural } from "./areas";
import { GUARD_WORKERS } from "./copy";
import { Chip, Facts } from "./parts";

export function AutonomyThresholds() {
  const read = useAsync("crew-thresholds", (signal) => crewApi.thresholds(signal), { keep: true });
  const route = useRoute();
  if (read.status === "loading") return <Loading label="Reading the thresholds" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can't read the thresholds" failure={read.error} onRetry={read.reload} />;
  const repo = route.name === "settings" ? route.repo : undefined;
  const t = read.data;
  const mark = t.proposed ? " · Proposed" : "";
  const promoteDays = t.promote_window_days || t.window_days;
  const promoteMerges = t.promote_merges || t.recovery_merges;
  const rows: { title: string; text: string; value: string }[] = [
    { title: "Window", text: "How far back Crew counts merges, reverts, and confirmed escapes for an area.", value: `${plural(t.window_days, "day")}${mark}` },
    {
      title: "Earn Full",
      text: `An area starts on On under a Full ceiling and earns Full once it has ${plural(promoteMerges, "clean merge")} in a row over ${plural(promoteDays, "day")}.`,
      value: `${plural(promoteMerges, "clean merge")}, ${plural(promoteDays, "day")}${mark}`,
    },
    { title: "Merges needed", text: "Below this many merges in the window an area says “Not enough data” and nothing changes.", value: `${t.min_merges}${mark}` },
    {
      title: "Demote when",
      text: "An area on Full drops to On on any revert, confirmed escape, or requested change in the window. A ceiling of On or Off is never changed.",
      value: `${t.trip_reverts} reverted, escape, or requested change${mark}`,
    },
    {
      title: "Return when",
      text: `A demoted area goes back to Full once it reaches ${plural(t.recovery_merges, "clean merge")} in a row within ${plural(t.recovery_days, "day")} since the lowering, with zero reverts, escapes, or requested changes.`,
      value: `${plural(t.recovery_merges, "clean merge")}, ${plural(t.recovery_days, "day")}${mark}`,
    },
  ];
  return (
    <section className="ap-set ar" aria-labelledby="ar-title" data-frame="autonomy-thresholds">
      <Button
        small
        className="ar-back"
        onClick={() => navigate({ name: "settings", section: "crew", crewPage: "areas", ...(repo ? { repo } : {}) })}
      >
        <ChevronLeft size={14} aria-hidden />
        Autopilot by area
      </Button>
      <header className="ap-set-head">
        <h2 id="ar-title">Crew › Autopilot by area › Thresholds</h2>
        <Chip tone="plain">Preview</Chip>
      </header>
      <p className="ap-lead">These are the defaults. They are read-only here. Engineering sets the values; they are not read from the repo file.</p>
      <div className="ar-set" role="list" aria-label="Thresholds">
        {rows.map((row) => (
          <div key={row.title} className="ar-setrow" role="listitem">
            <div><b>{row.title}</b><small>{row.text}</small></div>
            <span className="ar-val">{row.value}</span>
          </div>
        ))}
      </div>
      <section className="ap-box" aria-label="What counts">
        <h4 aria-level={3}>What counts</h4>
        <Facts
          rows={[
            { label: "An area", text: "The first two folders of a path, such as web/app or crates/orbyn-core" },
            { label: "A revert", text: "A merge that Crew or you reverted, counted against the area it touched most" },
            { label: "An escape", text: "A confirmed escape in the window; resets the clean streak and drops Full to On" },
            { label: "Effect", text: "While an area is on On, a High risk diff in it waits for you at the merge gate. The risk tier itself is unchanged." },
          ]}
        />
      </section>
      {t.proposed ? <div className="ar-chips"><span className="ar-mk">Proposed: Engineering sets the real values</span></div> : null}
      <p className="ar-note"><Info size={14} aria-hidden /><span>{GUARD_WORKERS}</span></p>
    </section>
  );
}
