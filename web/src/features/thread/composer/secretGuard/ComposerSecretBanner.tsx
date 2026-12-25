import { ShieldAlert } from "lucide-react";
import type { DetectedSecret } from "./composerSecretScan";
import "./guardCard.css";
import "./composerSecretBanner.css";

const MAX_VISIBLE_ITEMS = 4;

/**
 * Compact inline secret detection banner above the composer (#4580).
 * Displays only secret kinds and redacted previews — never raw secret values.
 */
export function ComposerSecretBanner({
  findings,
  onVaultAll,
  onDismiss,
}: {
  findings: readonly DetectedSecret[];
  onVaultAll(): void;
  onDismiss(): void;
}) {
  if (findings.length === 0) return null;

  const count = findings.length;
  const heading =
    count === 1
      ? "1 secret detected in draft"
      : `${count} secrets detected in draft`;
  const visible = findings.slice(0, MAX_VISIBLE_ITEMS);
  const overflow = count - visible.length;

  return (
    <div
      className="composer-secret-banner"
      role="region"
      aria-label="Inline secret detection"
      data-composer-secret-banner="active"
    >
      <div className="composer-secret-head">
        <span className="composer-secret-title" role="status" aria-live="polite" aria-atomic="true">
          <ShieldAlert size={14} aria-hidden />
          <span>{heading}</span>
        </span>
        <div className="composer-secret-actions">
          <button
            type="button"
            className="composer-secret-btn primary"
            data-secret-action="vault-all"
            onClick={onVaultAll}
          >
            Mask / Vault all
          </button>
          <button
            type="button"
            className="composer-secret-btn"
            data-secret-action="dismiss"
            onClick={onDismiss}
          >
            Dismiss
          </button>
        </div>
      </div>

      <ul className="composer-secret-list" aria-label="Detected secrets">
        {visible.map((item) => (
          <li
            key={`${item.id}-${item.start}`}
            className="composer-secret-pill"
            data-secret-kind={item.kind}
          >
            <span>{item.label}</span>
            <span aria-hidden>·</span>
            <span className="composer-secret-mono">{item.preview}</span>
          </li>
        ))}
        {overflow > 0 ? (
          <li className="composer-secret-pill" data-secret-overflow="true">
            +{overflow} more
          </li>
        ) : null}
      </ul>
    </div>
  );
}
