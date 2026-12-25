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
    case "escape":
      return `#/preview/crew/escape-detail${q(place.id)}`;
  }
}

export function PreviewNav({ children }: { children: ReactNode }) {
  return <CrewHref.Provider value={previewHref}>{children}</CrewHref.Provider>;
}
