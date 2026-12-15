import { useLayoutEffect, useState } from "react";
import { deferNavigation, navigationGuarded, registerNavigationGuard, type NavigationResume } from "../../../../product/state/navigationGuard";
import { goToHash } from "../../../../product/state/route";
import { ConfirmDialog } from "../../../../ui/Dialog";

/** Keep the editor's route while Back, a command or a native menu asks to leave it. */
export function ActionLeaveGuard({ busy, discard }: { busy: boolean; discard(): void }) {
  const [resume, setResume] = useState<NavigationResume | null>(null);
  useLayoutEffect(() => {
    const editor = window.location.hash;
    const previous = window.history.state;
    const owner = registerNavigationGuard(next => setResume(() => next), editor);
    function onHashChange() {
      const destination = window.location.hash;
      if (!navigationGuarded() || destination === editor) return;
      window.history.replaceState(previous, "", editor || "#/");
      deferNavigation(() => goToHash(destination.slice(1)));
    }
    function beforeUnload(event: BeforeUnloadEvent) {
      event.preventDefault();
      event.returnValue = true;
    }
    window.addEventListener("hashchange", onHashChange);
    window.addEventListener("beforeunload", beforeUnload);
    return () => {
      owner.dispose();
      window.removeEventListener("hashchange", onHashChange);
      window.removeEventListener("beforeunload", beforeUnload);
    };
  }, []);
  if (!resume || busy) return null;
  return <ConfirmDialog title="Discard action changes?" tone="danger" confirmLabel="Discard" cancelFocus
    onClose={() => setResume(null)} onConfirm={async () => resume(discard)}>
    Your changes to this action have not been saved.
  </ConfirmDialog>;
}
