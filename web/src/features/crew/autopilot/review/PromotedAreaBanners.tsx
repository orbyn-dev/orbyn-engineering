import type { AutopilotPromotedArea } from "../../../../generated/AutopilotPromotedArea";
import { routeHref } from "../../../../product/state/route";
import { LinkButton } from "../../../../ui/controls";
import { formatWhen } from "./liveQueue";

const countOf = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

function bodyOf(p: AutopilotPromotedArea): string {
  const mergesLabel = countOf(p.record.merges, "merge", "merges");
  const escapes = p.record.escapes ?? 0;
  let recordLine: string;
  if (p.record.reverts === 0 && escapes === 0) {
    recordLine =
      p.record.escapes != null
        ? `${mergesLabel} in ${p.record.window_days} days with no revert and no escape.`
        : `${mergesLabel} in ${p.record.window_days} days with none reverted.`;
  } else {
    const parts: string[] = [];
    if (p.record.reverts > 0) parts.push(countOf(p.record.reverts, "revert", "reverts"));
    if (escapes > 0) parts.push(countOf(escapes, "escape", "escapes"));
    recordLine = `10 consecutive clean merges (${mergesLabel}, ${parts.join(", ")} in ${p.record.window_days} days).`;
  }
  return `${recordLine} A High risk change in ${p.area} now merges by itself and goes to the top of this queue.`;
}

/** Plain-tone status banners for areas that recently earned Full and still hold it under a Full ceiling. */
export function PromotedAreaBanners({ promoted }: { promoted: readonly AutopilotPromotedArea[] | undefined }) {
  if (!promoted || promoted.length === 0) return null;
  return (
    <>
      {promoted.map((p) => (
        <div key={`${p.project_id}:${p.area_key}`} className="crew-bn crew-bn-plain" role="status">
          <span>
            <b>{`${p.area} earned Full on ${formatWhen(p.promoted_at)}.`}</b>
            {` ${bodyOf(p)}`}
          </span>
          <span className="crew-bn-acts">
            <LinkButton small href={routeHref({ name: "settings", section: "crew", crewPage: "areas", repo: p.project_id })}>
              Open the area
            </LinkButton>
          </span>
        </div>
      ))}
    </>
  );
}
