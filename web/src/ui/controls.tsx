import { Check, Copy, Loader2 } from "lucide-react";
import {
  useEffect,
  useId,
  useRef,
  useState,
  type AnchorHTMLAttributes,
  type ButtonHTMLAttributes,
  type HTMLAttributes,
  type ReactNode,
  type Ref,
} from "react";

export type ButtonTone = "primary" | "secondary" | "quiet" | "danger";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  ref?: Ref<HTMLButtonElement>;
  tone?: ButtonTone;
  small?: boolean;
  busy?: boolean;
  icon?: ReactNode;
}

const buttonClass = (tone: ButtonTone, small?: boolean, extra?: string) =>
  ["btn", `btn-${tone}`, small ? "btn-small" : "", extra ?? ""].filter(Boolean).join(" ");

export function Button({
  tone = "secondary",
  small,
  busy,
  icon,
  children,
  className,
  disabled,
  ...rest
}: ButtonProps) {
  return (
    <button
      type="button"
      {...rest}
      className={buttonClass(tone, small, className)}
      disabled={disabled || busy}
      aria-busy={busy ? true : rest["aria-busy"]}
    >
      {busy ? <Loader2 size={16} className="spin" aria-hidden /> : icon}
      {children}
    </button>
  );
}

interface LinkButtonProps extends AnchorHTMLAttributes<HTMLAnchorElement> {
  tone?: ButtonTone;
  small?: boolean;
  icon?: ReactNode;
}

export function LinkButton({ tone = "secondary", small, icon, children, className, ...rest }: LinkButtonProps) {
  return (
    <a {...rest} className={buttonClass(tone, small, className)}>
      {icon}
      {children}
    </a>
  );
}

interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  ref?: Ref<HTMLButtonElement>;
  label: string;
  pressed?: boolean;
  busy?: boolean;
}

export function IconButton({ label, pressed, busy, title, children, className, disabled, ...rest }: IconButtonProps) {
  return (
    <button
      type="button"
      {...rest}
      className={["icon-btn", className ?? ""].filter(Boolean).join(" ")}
      disabled={disabled || busy}
      aria-label={rest["aria-label"] ?? label}
      aria-pressed={pressed}
      aria-busy={busy ? true : rest["aria-busy"]}
      title={title ?? label}
    >
      {children}
    </button>
  );
}

interface FieldProps {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  reserveError?: boolean;
  children: (props: { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean }) => ReactNode;
}

export function Field({ label, hint, error, reserveError, children }: FieldProps) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy =
    [hint ? hintId : "", error ? errorId : ""].filter(Boolean).join(" ") || undefined;
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {children({ id, "aria-describedby": describedBy, "aria-invalid": error ? true : undefined })}
      {hint ? (
        <p id={hintId} className="field-hint">
          {hint}
        </p>
      ) : null}
      {error ? (
        <p key="error" id={errorId} className="field-error" role="alert">
          {error}
        </p>
      ) : reserveError ? (
        <p key="placeholder" className="field-error field-error-placeholder" aria-hidden="true">
          {"\u00a0"}
        </p>
      ) : null}
    </div>
  );
}

export type PillTone = "neutral" | "accent" | "warn" | "danger" | "info";

interface PillProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: PillTone;
  children: ReactNode;
}

export function Pill({ tone = "neutral", children, className, ...rest }: PillProps) {
  return (
    <span {...rest} className={["pill", `pill-${tone}`, className ?? ""].filter(Boolean).join(" ")}>
      {children}
    </span>
  );
}

export function CopyCommand({ command, label }: { command: string; label: string }) {
  const [copied, setCopied] = useState(false);
  const resetTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(resetTimer.current);
    };
  }, []);

  const copy = async () => {
    clearTimeout(resetTimer.current);
    try {
      await navigator.clipboard.writeText(command);
      if (!mounted.current) return;
      setCopied(true);
      resetTimer.current = setTimeout(() => {
        resetTimer.current = undefined;
        setCopied(false);
      }, 1500);
    } catch {
      if (mounted.current) setCopied(false);
    }
  };
  return (
    <div className="command">
      <code>{command}</code>
      <IconButton label={copied ? "Copied" : label} onClick={() => void copy()}>
        {copied ? <Check size={16} aria-hidden /> : <Copy size={16} aria-hidden />}
      </IconButton>
    </div>
  );
}
