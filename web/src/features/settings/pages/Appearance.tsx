import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { settingsLabel } from "../settingsSearch";
import { usePrefersReducedMotion } from "../../../lib/useLayout";
import { applyTheme, useUi, type ThemeChoice, type Typography } from "../../../product/state/ui";
import {
  NativeButton,
  ThemePreviewCard,
  ToggleSwitch,
  type ThemePreviewMode,
} from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { THEME_PRESETS } from "../../../styles/themes";
import { ENVIRONMENT_ICON_CHOICES } from "../EnvironmentIcon";
import { PreferenceGroups } from "../rows/PreferenceRows";

const DEFAULT_ANIMATED_PANEL_MS = 180;

const THEME_MODES: readonly { mode: Extract<ThemePreviewMode, ThemeChoice>; label: string }[] = [
  { mode: "system", label: "System" },
  { mode: "light", label: "Light" },
  { mode: "dark", label: "Dark" },
];

const SCALE_OPTIONS = [
  { value: "14", label: "90%", size: 14 },
  { value: "16", label: "100%", size: 16 },
  { value: "18", label: "110%", size: 18 },
  { value: "20", label: "125%", size: 20 },
] as const;

const nearestScaleValue = (uiSize: number): (typeof SCALE_OPTIONS)[number]["value"] => {
  let closest: (typeof SCALE_OPTIONS)[number] = SCALE_OPTIONS[1];
  let best = Math.abs(uiSize - closest.size);
  for (const option of SCALE_OPTIONS) {
    const distance = Math.abs(uiSize - option.size);
    if (distance < best) {
      best = distance;
      closest = option;
    }
  }
  return closest.value;
};

interface PresetChip {
  value: string;
  label: string;
  bg: string;
  accent: string;
}

const presetChipsFor = (scheme: "light" | "dark"): PresetChip[] => [
  scheme === "dark"
    ? { value: "", label: "Orbyn Dark", bg: "#09090b", accent: "#f4f4f5" }
    : { value: "", label: "Orbyn Light", bg: "#ffffff", accent: "#18181b" },
  ...THEME_PRESETS.filter((preset) => preset.scheme === scheme).map((preset) => ({
    value: preset.id,
    label: preset.name,
    bg: preset.colors["--color-background"] ?? (scheme === "dark" ? "#161616" : "#ffffff"),
    accent: preset.colors["--color-primary"] ?? (scheme === "dark" ? "#f4f4f5" : "#18181b"),
  })),
];

/** Unified System / Light / Dark cards. */
function ThemeChoiceRow() {
  const theme = useUi((state) => state.theme);
  const setTheme = useUi((state) => state.setTheme);
  const frameRef = useRef<number | null>(null);
  const groupRef = useRef<HTMLDivElement>(null);

  useEffect(() => () => {
    if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
  }, []);

  useLayoutEffect(() => {
    const group = groupRef.current;
    if (!group) return;
    const radios = group.querySelectorAll<HTMLElement>('[role="radio"]');
    const activeIdx = Math.max(0, THEME_MODES.findIndex((entry) => entry.mode === theme));
    radios.forEach((radio, index) => {
      radio.tabIndex = index === activeIdx ? 0 : -1;
    });
  }, [theme]);

  const choose = (next: ThemePreviewMode) => {
    if (next !== "system" && next !== "light" && next !== "dark") return;
    setTheme(next);
    applyTheme(next);
  };

  return (
    <SettingRow title={settingsLabel("appearance-theme")} description="Match your device, or pick a fixed look." stacked>
      <div
        ref={groupRef}
        className="theme-preview-grid"
        role="radiogroup"
        aria-label="Theme"
        onKeyDown={(event) => {
          const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
          if (!step) return;
          event.preventDefault();
          const radios = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')];
          const currentIdx = THEME_MODES.findIndex((entry) => entry.mode === theme);
          const nextIdx = ((currentIdx >= 0 ? currentIdx : 0) + step + THEME_MODES.length) % THEME_MODES.length;
          const next = THEME_MODES[nextIdx];
          if (!next) return;
          choose(next.mode);
          if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
          frameRef.current = requestAnimationFrame(() => {
            radios[nextIdx]?.focus();
          });
        }}
      >
        {THEME_MODES.map(({ mode, label }) => (
          <ThemePreviewCard
            key={mode}
            mode={mode}
            label={label}
            selected={theme === mode}
            onSelect={choose}
          />
        ))}
      </div>
    </SettingRow>
  );
}

/** Curated palette chips for Light or Dark mode. */
function PresetChipsRow({ scheme }: { scheme: "light" | "dark" }) {
  const key = scheme === "dark" ? "darkPreset" : "lightPreset";
  const value = useUi((state) => state[key]) ?? "";
  const theme = useUi((state) => state.theme);
  const setPrefs = useUi((state) => state.setPrefs);
  const title = settingsLabel(scheme === "dark" ? "appearance-dark-theme" : "appearance-light-theme");
  const chips = presetChipsFor(scheme);

  const select = (next: string) => {
    setPrefs({ [key]: next || null });
    applyTheme(theme);
  };

  return (
    <SettingRow title={title}>
      <div
        className="theme-preset-chips"
        role="radiogroup"
        aria-label={title}
        onKeyDown={(event) => {
          const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
          if (!step) return;
          event.preventDefault();
          const radios = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')];
          const currentIdx = Math.max(0, chips.findIndex((chip) => chip.value === value));
          const nextIdx = (currentIdx + step + chips.length) % chips.length;
          const next = chips[nextIdx];
          if (!next) return;
          select(next.value);
          radios[nextIdx]?.focus();
        }}
      >
        {chips.map((chip) => {
          const selected = value === chip.value;
          return (
            <button
              key={chip.value || "default"}
              type="button"
              role="radio"
              aria-checked={selected}
              tabIndex={selected ? 0 : -1}
              className="theme-preset-chip"
              data-selected={selected ? "true" : "false"}
              onClick={() => select(chip.value)}
            >
              <span
                className="theme-preset-swatch"
                style={{ background: chip.bg, borderColor: chip.accent }}
                aria-hidden="true"
              >
                <span className="theme-preset-dot" style={{ background: chip.accent }} />
              </span>
              <span>{chip.label}</span>
            </button>
          );
        })}
      </div>
    </SettingRow>
  );
}

/** A free-text font name; empty means the default. */
function FontRow({ title, label, value, save }: { title: string; label: string; value: string; save(next: string): void }) {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  if (seen !== value) {
    setSeen(value);
    setDraft(value);
  }
  return (
    <SettingRow title={title} description="Any installed font name">
      <input
        aria-label={label}
        placeholder="Any installed font"
        value={draft}
        spellCheck={false}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          if (draft.trim() !== value) save(draft.trim());
        }}
      />
      {value !== "" ? (
        <NativeButton
          size="sm"
          variant="ghost"
          aria-label={`Reset ${label} to default`}
          onClick={() => {
            setDraft("");
            save("");
          }}
        >
          Reset to default
        </NativeButton>
      ) : null}
    </SettingRow>
  );
}

const ADVANCED_SIZES: readonly { key: "chatSize" | "codeSize" | "terminalSize"; title: string; min: number; max: number; fallback: number; note: string }[] = [
  { key: "chatSize", title: settingsLabel("appearance-chat-size"), min: 11, max: 22, fallback: 16, note: "Messages and tool calls" },
  { key: "codeSize", title: settingsLabel("appearance-code-size"), min: 10, max: 22, fallback: 13, note: "Diffs, code blocks and files" },
  { key: "terminalSize", title: settingsLabel("appearance-terminal-size"), min: 8, max: 24, fallback: 12, note: "The terminal tab" },
];

function FontsAndSizesGroup() {
  const typography = useUi((state) => state.typography);
  const theme = useUi((state) => state.theme);
  const setPrefs = useUi((state) => state.setPrefs);
  const update = (patch: Partial<Typography>) => {
    setPrefs({ typography: { ...typography, ...patch } });
    applyTheme(theme);
  };
  return (
    <>
      <SettingGroup>
        <FontRow title={settingsLabel("appearance-interface-font")} label="Interface font" value={typography.uiFont} save={(uiFont) => update({ uiFont })} />
        <FontRow title={settingsLabel("appearance-code-font")} label="Code font" value={typography.codeFont} save={(codeFont) => update({ codeFont })} />
        {ADVANCED_SIZES.map(({ key, title, min, max, fallback, note }) => (
          <SettingRow key={key} title={title} description={note}>
            <span className="unit-field">
              <input
                type="number"
                aria-label={title}
                min={min}
                max={max}
                value={typography[key]}
                onChange={(event) => {
                  const size = Number(event.target.value);
                  if (size >= min && size <= max) update({ [key]: size });
                }}
              />
              <span className="t3">px</span>
              {typography[key] !== fallback ? (
                <NativeButton size="sm" aria-label={`Reset ${title}`} onClick={() => update({ [key]: fallback })}>
                  Reset
                </NativeButton>
              ) : null}
            </span>
          </SettingRow>
        ))}
      </SettingGroup>
      <div className="set-card set-preview">
        <small className="t3">Preview</small>
        <span style={{ fontSize: typography.chatSize }}>The redirect ignores the next parameter.</span>
        <span className="mono" style={{ fontSize: typography.codeSize }}>const next = params.get("next");</span>
      </div>
    </>
  );
}

/** What this environment publishes to every viewer. */
function EnvironmentGroup() {
  const themeChoices = [
    { value: "", label: "None" },
    ...THEME_MODES.map((choice) => ({ value: choice.mode, label: choice.label })),
    ...THEME_PRESETS.map((preset) => ({ value: preset.id, label: preset.name })),
  ];
  return (
    <>
      <p className="setting-group-desc">Published to every viewer of this computer.</p>
      <PreferenceGroups
        groups={[
          {
            title: "",
            rows: [
              {
                key: "default_theme",
                title: settingsLabel("appearance-default-theme"),
                description: "The theme a viewer starts with",
                options: themeChoices,
              },
              {
                key: "environment_icon",
                title: settingsLabel("appearance-environment-icon"),
                description: "Shown next to this computer’s name",
                options: ENVIRONMENT_ICON_CHOICES,
              },
            ],
          },
        ]}
      />
    </>
  );
}

export function AppearanceSection() {
  const theme = useUi((state) => state.theme);
  const typography = useUi((state) => state.typography);
  const contrast = useUi((state) => state.contrast);
  const panelMs = useUi((state) => state.panelAnimationMs);
  const setPanelMs = useUi((state) => state.setPanelAnimationMs);
  const multiline = useUi((state) => state.multilineRows);
  const setPrefs = useUi((state) => state.setPrefs);
  const osReduced = usePrefersReducedMotion();
  const motionReduced = panelMs === 0 || osReduced;
  const wrapTitle = settingsLabel("appearance-wrap-titles");
  const motionTitle = settingsLabel("appearance-panel-animations");

  return (
    <>
      <SettingGroup>
        <ThemeChoiceRow />
        {theme === "light" || theme === "system" ? <PresetChipsRow scheme="light" /> : null}
        {theme === "dark" || theme === "system" ? <PresetChipsRow scheme="dark" /> : null}
      </SettingGroup>

      <SettingGroup title="Readability">
        <SettingRow
          settingId="appearance-interface-size"
          title={settingsLabel("appearance-interface-size")}
          description="Zoom level for the sidebar, settings, and menus."
        >
          <Segmented
            label={settingsLabel("appearance-interface-size")}
            value={nearestScaleValue(typography.uiSize)}
            options={SCALE_OPTIONS.map(({ value, label }) => ({ value, label }))}
            onChange={(next) => {
              const size = Number(next);
              setPrefs({ typography: { ...typography, uiSize: size } });
              applyTheme(theme);
            }}
          />
        </SettingRow>
        <SettingRow
          settingId="appearance-contrast"
          title={settingsLabel("appearance-contrast")}
          description="Stronger borders and text contrast."
        >
          <Segmented
            label="Contrast"
            value={contrast}
            options={[
              { value: "normal", label: "Standard" },
              { value: "more", label: "Higher" },
            ]}
            onChange={(next) => {
              setPrefs({ contrast: next });
              applyTheme(theme);
            }}
          />
        </SettingRow>
        <SettingRow
          settingId="appearance-panel-animations"
          title={motionTitle}
          description={osReduced ? "Following your system’s Reduce Motion setting." : "Turns off panel slides and transitions."}
        >
          <ToggleSwitch
            checked={motionReduced}
            disabled={osReduced}
            onChange={(checked) => setPanelMs(checked ? 0 : DEFAULT_ANIMATED_PANEL_MS)}
            label={motionTitle}
            className="setting-toggle-bare"
          />
        </SettingRow>
        <SettingRow title={wrapTitle}>
          <ToggleSwitch
            className="setting-toggle-bare"
            label={wrapTitle}
            checked={multiline}
            onChange={(checked) => setPrefs({ multilineRows: checked })}
          />
        </SettingRow>
      </SettingGroup>

      <AdvancedGroup
        id="appearance-more"
        label="Fonts & code size"
        summary="Interface font, code font, and chat, code & terminal sizes"
      >
        <FontsAndSizesGroup />
        <EnvironmentGroup />
      </AdvancedGroup>
    </>
  );
}
