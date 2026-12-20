import type { ReactNode } from "react";
import { CrewHref, type CrewPlace } from "./nav";

const q = (id: string) => `?id=${encodeURIComponent(id)}`;

/** The frame a place opens in the Preview route. Only the Preview chunk imports this file, so no frame hash ships in the app. */
function previewHref(place: CrewPlace): string {
  switch (place.page) {
    case "crew":
      return "#/settings/crew";
    case "coverage":
      return "#/preview/crew/capacity-live-coverage";
    case "capacity":
      return "#/preview/crew/capacity-live-settings";
    case "escapes":
      return "#/preview/crew/escape-log";
    case "possible":
      return "#/preview/crew/escape-possible";
    case "escape-dashboard":
      return "#/preview/crew/escape-dashboard";
    case "escape-settings":
      return "#/preview/crew/escape-settings";
    case "escape":
      return `#/preview/crew/escape-detail${q(place.id)}`;
    case "oracle":
      return "#/preview/crew/oracle-settings";
    case "oracle-report":
      return "#/preview/crew/oracle-report";
    case "backtest":
      // The live backtest page is retired; the Preview Settings link returns to the sample settings frame.
      return "#/preview/crew/backtest-settings";
    case "estimate":
      return "#/preview/crew/backtest-estimate";
    case "report":
      return `#/preview/crew/backtest-report${q(place.id)}`;
  }
}

export function PreviewNav({ children }: { children: ReactNode }) {
  return <CrewHref.Provider value={previewHref}>{children}</CrewHref.Provider>;
}
