import { navigate } from "../../../../product/state/route";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { useRepo } from "./AutonomyAreas";
import { BackgroundCards } from "./Background";
import { backgroundView } from "./backgroundModel";
import { useBackground } from "./useBackground";
import { useWatchFocus } from "./watchFocus";
import "../../shared/design.css";

/**
 * The Crew tab in the side panel (Crew Designs `background-narrow-panel`): its own header, the Crew views, and the
 * project's background crews as cards. Read-only: Open in Crew and a card only navigate; a card of a watch also asks
 * the Background tab for that watch, as a Needs you row does.
 */
export function CrewPanelTab() {
  const repo = useRepo();
  return (
    <section className="ap-crew-tab" aria-label="Crew">
      <div className="cx-phd2">
        <span className="cx-cwpv" style={{ marginLeft: 0 }}>Preview</span>
        <span className="cx-pha">
          <Button small tone="quiet" onClick={() => navigate({ name: "crew", tab: "background" })}>
            Open in Crew
          </Button>
        </span>
      </div>
      <div className="cx-cwpseg" style={{ padding: "8px 10px", flex: "none" }}>
        <span className="cx-segx" role="tablist" aria-label="Crew views">
          <span role="tab" aria-selected="true" className="cx-on">Background</span>
        </span>
      </div>
      {repo === "loading" ? (
        <Loading label="Reading background crews" rows={4} />
      ) : repo === null ? (
        <Empty title="No git project">
          <p>Background crews belong to a git project.</p>
        </Empty>
      ) : (
        <Crews project={repo.id} />
      )}
    </section>
  );
}

function Crews({ project }: { project: string }) {
  const read = useBackground(project);
  if (read.status === "loading") return <Loading label="Reading background crews" rows={4} />;
  if (!read.data) return <ErrorState title="Can’t read background crews" failure={read.error!} onRetry={() => void read.reload()} />;
  const view = backgroundView(read.data, new Date());
  if (view.crews.length === 0) {
    return (
      <Empty title="No background crews yet">
        <p>A background crew starts when something happens in the repo, like CI failing or a dependency update, runs the whole flow, and waits for your review.</p>
      </Empty>
    );
  }
  return (
    <BackgroundCards
      crews={view.crews}
      onOpen={(crew) => {
        if (crew.watch) useWatchFocus.getState().ask(crew.id, project);
        navigate({ name: "crew", tab: "background" });
      }}
    />
  );
}
