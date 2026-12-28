import type { RoutingChoice, TurnRoute } from "../../../../product/timeline/types";

function Choice({ label, value }: { label: string; value: RoutingChoice }) {
  const { model, effort } = value;
  if (!model && !effort) return null;
  const effortText = effort && `${effort[0]!.toUpperCase()}${effort.slice(1)} effort`;
  return <><dt>{label}</dt><dd>{[model, effortText].filter(Boolean).join(" · ")}</dd></>;
}

export function TurnModelDetails({ routes }: { routes: readonly TurnRoute[] }) {
  return routes.map(({ attempt, requested, driver, sent, reported }) => (
    <div className="turn-routing" key={attempt}>
      {(routes.length > 1 || attempt > 1) && <strong>Attempt {attempt}</strong>}
      <dl aria-label="Model details">
        <Choice label="Requested" value={requested} />
        <Choice label="Driver" value={driver} />
        {sent && <Choice label="Sent" value={sent} />}
        {reported && <Choice label="Provider confirmed" value={reported} />}
      </dl>
    </div>
  ));
}
