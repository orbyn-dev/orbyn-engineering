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
  const [visible, setVisible] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const local = isLoopback(window.location.hostname);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !key.trim()) return;
    setVisible(false);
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
            ? "Use your launch link or enter the remote service’s access key."
            : "Enter the access key set for this service."}
        </p>
        <Field label="Access key" error={error}>
          {(props) => (
            <div className="access-key-field">
              <input
                {...props}
                type={visible ? "text" : "password"}
                autoComplete="current-password"
                autoCapitalize="none"
                spellCheck={false}
                value={key}
                autoFocus
                disabled={busy}
                onChange={(event) => { setKey(event.target.value); setError(null); }}
              />
              <NativeButton
                variant="ghost"
                size="sm"
                aria-label={visible ? "Hide access key" : "Show access key"}
                aria-controls={props.id}
                disabled={busy}
                onClick={() => setVisible((shown) => !shown)}
                icon={visible ? <EyeOff size={16} aria-hidden /> : <Eye size={16} aria-hidden />}
              />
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
