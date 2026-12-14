import type { JSX } from "react";

export type BotFaceRole = "chief" | "builder" | "reviewer" | "researcher";

export type BotFaceState =
  | "idle"
  | "thinking"
  | "coding"
  | "reviewing"
  | "waiting"
  | "done"
  | "failed";

export interface BotFaceSpec {
  label: string;
  defaultRole: BotFaceRole;
  animation: string;
  durationMs: number;
  ringToken: string;
  accentToken: string;
}

export const BOT_FACE_SPECS: Readonly<Record<BotFaceState, BotFaceSpec>> = {
  idle: {
    label: "Idle",
    defaultRole: "chief",
    animation: "blink-breathe",
    durationMs: 4500,
    ringToken: "roles.chief",
    accentToken: "roles.chief",
  },
  thinking: {
    label: "Thinking",
    defaultRole: "researcher",
    animation: "orbital-glance",
    durationMs: 3200,
    ringToken: "roles.researcher",
    accentToken: "semantic.purple",
  },
  coding: {
    label: "Coding",
    defaultRole: "builder",
    animation: "rhythmic-pulse",
    durationMs: 2000,
    ringToken: "roles.builder",
    accentToken: "semantic.accent",
  },
  reviewing: {
    label: "Reviewing",
    defaultRole: "reviewer",
    animation: "scan-sweep",
    durationMs: 2400,
    ringToken: "roles.reviewer",
    accentToken: "semantic.green",
  },
  waiting: {
    label: "Waiting",
    defaultRole: "builder",
    animation: "amber-breathe",
    durationMs: 2600,
    ringToken: "semantic.amberBorder",
    accentToken: "semantic.amber",
  },
  done: {
    label: "Done",
    defaultRole: "reviewer",
    animation: "spring-settle",
    durationMs: 900,
    ringToken: "semantic.greenBorder",
    accentToken: "semantic.green",
  },
  failed: {
    label: "Failed",
    defaultRole: "builder",
    animation: "calm-alert",
    durationMs: 1800,
    ringToken: "semantic.redBorder",
    accentToken: "semantic.red",
  },
};

export type BotFaceSize = 22 | 28 | 36;

export interface NativeBotFaceProps {
  state: BotFaceState;
  role?: BotFaceRole;
  size?: BotFaceSize;
  label?: string;
  decorative?: boolean;
  className?: string;
}

function renderRoleHead(role: BotFaceRole): JSX.Element {
  switch (role) {
    case "chief":
      return (
        <>
          <circle cx="32" cy="9.5" r="2.8" fill="var(--role-chief)" />
          <path
            d="M26.8 17.7 C30 14.5 34 14.5 37.2 17.7 L49.8 30.3 C53 33.5 53 37.5 49.8 40.7 L37.2 53.3 C34 56.5 30 56.5 26.8 53.3 L14.2 40.7 C11 37.5 11 33.5 14.2 30.3 Z"
            fill="var(--role-chief)"
          />
          <path
            d="M28.2 19.6 C30.6 17.2 33.4 17.2 35.8 19.6 L44.5 28.3"
            fill="none"
            stroke="var(--bot-eye-light)"
            strokeOpacity={0.32}
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </>
      );
    case "builder":
      return (
        <>
          <path
            d="M21 14 H28 L30 16.5 H34 L36 14 H43 L51 22 V42 L43 50 H21 L13 42 V22 Z"
            fill="var(--role-builder)"
            stroke="var(--role-builder)"
            strokeWidth="2"
            strokeLinejoin="round"
          />
          <path
            d="M18 22 L22 18 H27"
            fill="none"
            stroke="var(--bot-eye-light)"
            strokeOpacity={0.28}
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        </>
      );
    case "reviewer":
      return (
        <>
          <path
            d="M14 21 C14 16.6 17.6 13 22 13 H42 C46.4 13 50 16.6 50 21 V32.5 C50 43.2 41.6 49.8 32 53 C22.4 49.8 14 43.2 14 32.5 Z"
            fill="var(--role-reviewer)"
          />
          <rect
            x="19"
            y="23.5"
            width="26"
            height="13.5"
            rx="6.75"
            fill="var(--bot-chief-eye)"
            fillOpacity={0.32}
          />
          <path
            d="M40.5 18.2 L42.3 20 L45.5 16.6"
            fill="none"
            stroke="var(--bot-eye-light)"
            strokeOpacity={0.88}
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "researcher":
      return (
        <>
          <path
            d="M32 13 C39.2 13 42.6 16.4 43.4 20.6 C47.6 21.4 51 24.8 51 32 C51 39.2 47.6 42.6 43.4 43.4 C42.6 47.6 39.2 51 32 51 C24.8 51 21.4 47.6 20.6 43.4 C16.4 42.6 13 39.2 13 32 C13 24.8 16.4 21.4 20.6 20.6 C21.4 16.4 24.8 13 32 13 Z"
            fill="var(--role-researcher)"
          />
          <path
            d="M21 20.5 C23.2 17.8 26.2 16.5 29.5 16.3"
            fill="none"
            stroke="var(--bot-eye-light)"
            strokeOpacity={0.32}
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </>
      );
  }
}

function renderEyes(role: BotFaceRole, state: BotFaceState): JSX.Element {
  const fill = role === "chief" ? "var(--bot-chief-eye)" : "var(--bot-eye-light)";
  if (state === "done") {
    return (
      <g className="crew-native-face-eyes">
        <path
          d="M22.5 33 Q26.4 28.5 30.3 33"
          fill="none"
          stroke={fill}
          strokeWidth="3.2"
          strokeLinecap="round"
        />
        <path
          d="M33.7 33 Q37.6 28.5 41.5 33"
          fill="none"
          stroke={fill}
          strokeWidth="3.2"
          strokeLinecap="round"
        />
      </g>
    );
  }
  if (state === "failed") {
    return (
      <g className="crew-native-face-eyes">
        <path
          d="M23.5 29 L29.5 35 M29.5 29 L23.5 35"
          fill="none"
          stroke={fill}
          strokeWidth="2.8"
          strokeLinecap="round"
        />
        <path
          d="M34.5 29 L40.5 35 M40.5 29 L34.5 35"
          fill="none"
          stroke={fill}
          strokeWidth="2.8"
          strokeLinecap="round"
        />
      </g>
    );
  }
  const y = role === "chief" ? 30.5 : role === "reviewer" ? 26.5 : 27.5;
  const h = role === "chief" ? 10 : role === "reviewer" ? 7.5 : 9.2;
  const rx = role === "builder" ? 2.4 : 2.2;
  return (
    <g className="crew-native-face-eyes">
      <rect x="23.6" y={y} width="4.6" height={h} rx={rx} fill={fill} />
      <rect x="35.8" y={y} width="4.6" height={h} rx={rx} fill={fill} />
    </g>
  );
}

export function NativeBotFace({
  state,
  role,
  size = 28,
  label,
  decorative = false,
  className,
}: NativeBotFaceProps): JSX.Element {
  const spec = BOT_FACE_SPECS[state];
  const resolvedRole = role ?? spec.defaultRole;
  const svgSize = Math.max(14, Math.round(size * 0.72));
  const accessibleLabel = label ?? `${resolvedRole} bot (${spec.label})`;
  const classes = [
    "crew-native-face",
    `crew-role-${resolvedRole}`,
    `crew-state-${state}`,
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <span
      className={classes}
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : accessibleLabel}
      aria-hidden={decorative ? "true" : undefined}
      data-state={state}
      data-role={resolvedRole}
      data-size={String(size)}
      data-animation={spec.animation}
      data-ring-token={spec.ringToken}
      data-accent-token={spec.accentToken}
    >
      <svg
        className="crew-native-face-svg"
        width={svgSize}
        height={svgSize}
        viewBox="0 0 64 64"
        aria-hidden="true"
      >
        {renderRoleHead(resolvedRole)}
        {renderEyes(resolvedRole, state)}
      </svg>
    </span>
  );
}
