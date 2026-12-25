import { Eye, EyeOff } from "lucide-react";
import { useState, type FormEvent } from "react";
import { api } from "./api";
import { toFailure } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { Logo } from "../../product/ui/Logo";
import "./styles/start.css";
import { NativeButton } from "../../ui/native";

const isLoopback = (host: string) =>
  host === "localhost" || host === "127.0.0.1" || host === "[::1]" || host.endsWith(".localhost");

export function SignIn({ onSignedIn }: { onSignedIn(): void }) {
  const [key, setKey] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const local = isLoopback(window.location.hostname);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !key.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await api.signIn(key.trim());
      setKey("");
      onSignedIn();
    } catch (failure) {
      const known = toFailure(failure);
      setError(known.status === 401 ? "That access key isn't valid." : known.message);
      setBusy(false);
    }
  };

  return (
    <main className="standalone service-sign-in">
      <form className="standalone-card" onSubmit={(event) => void submit(event)}>
        <span className="brand">
          <Logo size={28} />
          Orbyn Engineering
        </span>
        <h1 tabIndex={-1} data-page-title>
          Sign in to this service
        </h1>
        <p className="standalone-lede">
          {local
            ? "Open from the launch link, or enter an access key."
            : "Enter the access key set for this service."}
        </p>
        <Field label="Access key" error={error}>
          {(props) => (
            <div className="sign-in-key-field">
              <input
                {...props}
                type={revealed ? "text" : "password"}
                autoComplete="current-password"
                placeholder="Paste access key"
                value={key}
                autoFocus
                disabled={busy}
                onChange={(event) => { setKey(event.target.value); setError(null); }}
              />
              <button
                type="button"
                className="icon-btn sign-in-toggle"
                aria-label={revealed ? "Hide access key" : "Show access key"}
                aria-pressed={revealed}
                title={revealed ? "Hide access key" : "Show access key"}
                disabled={busy}
                onClick={() => setRevealed((prev) => !prev)}
              >
                {revealed ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}
              </button>
            </div>
          )}
        </Field>
        <NativeButton type="submit" variant="primary" busy={busy} disabled={busy || !key.trim()}>
          Sign in
        </NativeButton>
      </form>
    </main>
  );
}
