import type { JSX } from "react";
import "./botFaceShim.css";

export type BotRole = "chief" | "build" | "review" | "research";
export type BotState = "idle" | "thinking" | "working" | "compacting" | "waiting" | "failed";

function RoleHead({ role }: { role: BotRole }): JSX.Element {
  switch (role) {
    case "chief":
      return (
        <>
          <line
            x1="32"
            y1="11"
            x2="32"
            y2="18"
            stroke="var(--crew-bot-chief)"
            strokeWidth="3"
            strokeLinecap="round"
          />
          <circle cx="32" cy="8.5" r="3.5" fill="var(--crew-bot-chief)" />
          <rect
            x="16"
            y="20"
            width="32"
            height="32"
            rx="9"
            transform="rotate(45 32 36)"
            fill="var(--crew-bot-chief)"
          />
          <g className="ch-bot-eyes">
            <rect x="23" y="32.5" width="5" height="7" rx="2.5" fill="var(--crew-bot-eye-dark)" />
            <rect x="36" y="32.5" width="5" height="7" rx="2.5" fill="var(--crew-bot-eye-dark)" />
          </g>
        </>
      );
    case "build":
      return (
        <>
          <path
            d="M 20 12 L 26 12 L 28 16 L 36 16 L 38 12 L 44 12 L 54 22 L 54 44 L 44 54 L 20 54 L 10 44 L 10 22 Z"
            fill="var(--crew-bot-build)"
          />
          <g className="ch-bot-eyes">
            <rect x="21" y="30" width="6" height="8.5" rx="3" fill="var(--crew-bot-eye-light)" />
            <rect x="37" y="30" width="6" height="8.5" rx="3" fill="var(--crew-bot-eye-light)" />
          </g>
        </>
      );
    case "review":
      return (
        <>
          <path
            d="M 32 8 L 52 15 L 52 32 C 52 44.5 43.2 52.5 32 57 C 20.8 52.5 12 44.5 12 32 L 12 15 Z"
            fill="var(--crew-bot-review)"
          />
          <rect x="17" y="23" width="30" height="14" rx="7" fill="var(--crew-bot-visor)" />
          <g className="ch-bot-eyes">
            <circle cx="25.5" cy="30" r="2.6" fill="var(--crew-bot-eye-light)" />
            <circle cx="38.5" cy="30" r="2.6" fill="var(--crew-bot-eye-light)" />
          </g>
          <path
            d="M 26 44 L 30 48 L 39 39"
            stroke="var(--crew-bot-eye-light)"
            strokeWidth="3"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
          />
        </>
      );
    case "research":
      return (
        <>
          <path
            d="M 32 10 C 40 10 43 16 43 19 C 46 19 54 22 54 32 C 54 42 46 45 43 45 C 43 48 40 54 32 54 C 24 54 21 48 21 45 C 18 45 10 42 10 32 C 10 22 18 19 21 19 C 21 16 24 10 32 10 Z"
            fill="var(--crew-bot-research)"
          />
          <g className="ch-bot-eyes">
            <circle cx="25" cy="31" r="4.2" fill="var(--crew-bot-eye-light)" />
            <circle cx="39" cy="29.5" r="2.8" fill="var(--crew-bot-eye-light)" />
          </g>
        </>
      );
  }
}

export function BotFace({
  role,
  state = "idle",
  size = 32,
  halo,
  animated = true,
  pillLabel,
}: {
  role: BotRole;
  state?: BotState;
  size?: 16 | 24 | 28 | 32 | 56;
  halo?: 28 | 34 | 40 | 72;
  animated?: boolean;
  pillLabel?: string;
}): JSX.Element {
  const rootClass = [
    "ch-bot",
    `ch-bot-${role}`,
    `ch-bot-state-${state}`,
    animated ? "ch-bot-animated" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const svg = (
    <svg
      className="ch-bot-svg"
      width={size}
      height={size}
      viewBox="0 0 64 64"
      aria-hidden="true"
    >
      <RoleHead role={role} />
    </svg>
  );

  return (
    <span className={rootClass} data-role={role} data-state={state}>
      {pillLabel ? (
        <span className="ch-bot-pill">
          <span className="ch-bot-pill-dot" aria-hidden="true" />
          <span>{pillLabel}</span>
        </span>
      ) : null}
      {halo ? (
        <span className="ch-bot-halo" style={{ width: halo, height: halo }}>
          {svg}
        </span>
      ) : (
        svg
      )}
    </span>
  );
}
