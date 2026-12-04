import { useWaited } from "../../../lib/motion";

/** One placeholder section: the heading bar and three lines, the shape the frame draws for a section still to come. */
const ShapeSection = () => (
  <div className="rp-skel-sec" aria-hidden>
    <span className="rp-skel rp-skel-sechead" />
    <span className="rp-skel rp-skel-wide" />
    <span className="rp-skel rp-skel-mid" />
    <span className="rp-skel rp-skel-most" />
  </div>
);

/**
 * Crew Designs, frame `runpage-loading`: the Run page while the task's records are read. The tab opens at once and no page
 * is drawn for the first 400 ms, so a quick read never flashes a skeleton. Past that the shape of what is coming is drawn:
 * the labels that do not change stay, and the signed proof card says it is being checked. Nothing here is a value: no
 * section, no count and no copy the page has not read yet.
 */
export function RunPageShape({ slow: waited }: { slow?: boolean } = {}) {
  // The Run tab owns the 400 ms wait while either of the page's reads is loading, so it hands the answer down: a shape mounted
  // in the page after the task read answered follows the tab's wait instead of starting a second one, and never blinks away.
  const own = useWaited(true);
  const slow = waited ?? own;
  return (
    <section className="rp" aria-label="Run page" aria-busy="true">
      <span className="sr-only" role="status">Reading the run</span>
      {slow ? (
        <>
          <div className="rp-skel-head" aria-hidden>
            <span className="rp-skel rp-skel-title" />
            <span className="rp-skel rp-skel-sub" />
          </div>
          <div className="rp-actions">
            <span className="rp-muted">On this device. Nothing is uploaded.</span>
          </div>
          <div className="rp-skel-secs" aria-hidden>
            <ShapeSection />
            <ShapeSection />
            <ShapeSection />
            <ShapeSection />
          </div>
          <div className="rp-sec">
            <h3>Signed proof <span className="rp-chip rp-muted">Checking…</span></h3>
            <span className="rp-skel rp-skel-wide" aria-hidden />
            <span className="rp-skel rp-skel-most" aria-hidden />
          </div>
        </>
      ) : null}
    </section>
  );
}
