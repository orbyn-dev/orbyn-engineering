import { TriangleAlert } from "lucide-react";
import { navigate } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import { useTrackers } from "../api";
import { TRACKER_NAMES } from "../contract";
import { TRACKER_BADGES, knownTrackers, trackerDetail, trackerLine, trackerStatus } from "../model/model";
import { StatusChip } from "./TrackerTokens";
import "./trackers.css";

/**
 * The Welcome page's Issue trackers section: each tracker with where its credential stands. The page never takes a token:
 * Add token… and Replace… go to Settings › Source control, where the one token dialog lives. Nothing is drawn until the
 * service reports its trackers.
 */
export function WelcomeTrackers() {
  const { rows } = useTrackers();
  if (rows === null) return null;
  const list = knownTrackers(rows);
  const failing = list.find((row) => trackerStatus(row) === "attention");
  const toSettings = () => navigate({ name: "settings", section: "source-control", tab: "forges" });
  return (
    <section aria-labelledby="welcome-trackers">
      <h2 id="welcome-trackers">Issue trackers</h2>
      {failing ? (
        <p className="trk-welcome-warn" role="alert"><TriangleAlert size={14} aria-hidden />{TRACKER_NAMES[failing.tracker]} needs attention{trackerDetail(failing) ? `: ${trackerDetail(failing)}` : "."} Replace the token or remove it in Settings › Source control.</p>
      ) : null}
      <ul className="trk-welcome" aria-label="Issue trackers">
        {list.map((row) => {
          const status = trackerStatus(row);
          const name = TRACKER_NAMES[row.tracker];
          const showLine = row.tracker === "github" || status !== "not_connected" || Boolean(trackerDetail(row));
          return (
            <li key={row.tracker}>
              <span className="set-mark" aria-hidden>{TRACKER_BADGES[row.tracker]}</span>
              <span><b>{name}</b>{showLine ? <small>{trackerLine(row)}</small> : null}</span>
              <StatusChip status={status} />
              {row.tracker !== "github" && status === "not_connected" ? <Button small aria-label={`Add a token for ${name}`} onClick={toSettings}>Add token…</Button> : null}
              {row.tracker !== "github" && (status === "saved" || status === "attention") ? <Button small tone="quiet" aria-label={`Replace the token for ${name}`} onClick={toSettings}>Replace…</Button> : null}
            </li>
          );
        })}
      </ul>
      <p className="trk-welcome-note">Host and API tokens are kept in your keychain.</p>
    </section>
  );
}
