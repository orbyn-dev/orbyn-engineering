import type { RefObject } from "react";
import { NativeButton } from "../../ui/native";

/** What an account adds, and what it never moves. The page a signed-out person sees first. */
export function SignedOutHome({ notice, inviteRequired, onSignIn, onCreate, headingRef }: { notice: string | null; inviteRequired: boolean; onSignIn(): void; onCreate(): void; headingRef?: RefObject<HTMLHeadingElement | null> }) {
  return (
    <>
      {notice ? <p className="ac-done" role="status">{notice}</p> : null}
      <section className="ac-card" data-wide data-full aria-label="Sign in to sync settings">
        <h2 ref={headingRef} tabIndex={headingRef ? -1 : undefined}>Sign in to sync settings</h2>
        <p>Optional. Syncs appearance, keybindings, and preferences across devices — your code, threads, and secrets stay local.</p>
        <div className="ac-acts">
          <NativeButton variant="primary" onClick={onSignIn}>Sign in</NativeButton>
          <NativeButton onClick={onCreate}>Create account</NativeButton>
        </div>
        {inviteRequired ? <p className="ac-sub">Creating an account needs an invite code while sign-up is invite-only.</p> : null}
      </section>
    </>
  );
}
