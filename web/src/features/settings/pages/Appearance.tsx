import { settingsLabel } from "../settingsSearch";
import { AlertTriangle } from "lucide-react";
import { useContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import { navigate } from "../../../product/state/route";
import { isMacClient } from "../../../lib/platform";
import { SettingsSubPageContext } from "../subPage";
import { MAX_PANEL_ANIMATION_MS } from "../../../product/panels/panelAnimations";
import { applyTheme, useUi, type ThemeChoice, type Typography } from "../../../product/state/ui";
import {
  NativeButton,
  NativeSelect,
  ThemePreviewCard,
  ToggleSwitch,
  type ThemePreviewMode,
} from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { displayColour, isColour, presetById, readThemeFile, THEME_PRESETS, THEME_TOKENS, type ThemeColors } from "../../../styles/themes";
import { ENVIRONMENT_ICON_CHOICES } from "../EnvironmentIcon";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { PickedCard, ThemeInspectorLayer } from "./ThemeInspector";
import type { Inspected } from "./inspectColour";

/** What this environment publishes to every viewer, and when its theme was set. */
function EnvironmentGroup() {
  const themeChoices = [
    { value: "", label: "None" },
    ...choices.map((choice) => ({ value: choice.value, label: choice.label })),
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

/** Each change leaves the other effective layout settings, including custom widths, untouched. */
function SidebarRows() {
  const collapsed = useUi(state => state.sidebarCollapsed);
  const multiline = useUi(state => state.multilineRows);
  const setPrefs = useUi(state => state.setPrefs);
  const title = settingsLabel("appearance-layout");
  const wrap = settingsLabel("appearance-wrap-titles");
  return <>
    <SettingRow title={title}>
      <ToggleSwitch className="setting-toggle-bare" label={title} checked={!collapsed} onChange={shown => setPrefs({ sidebarCollapsed: !shown })} />
    </SettingRow>
    <SettingRow title={wrap}>
      <ToggleSwitch className="setting-toggle-bare" label={wrap} checked={multiline} onChange={checked => setPrefs({ multilineRows: checked })} />
    </SettingRow>
  </>;
}

const choices: { value: ThemeChoice; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

const THEME_MODES: readonly { mode: ThemePreviewMode; label: string }[] = [
  { mode: "light", label: "Light" },
  { mode: "dark", label: "Dark" },
  { mode: "dim", label: "Dim" },
];

/** Visual Light, Dark and Dim theme cards plus a Match system appearance toggle. */
function ThemeChoiceRow() {
  const theme = useUi((state) => state.theme);
  const darkPreset = useUi((state) => state.darkPreset);
  const setTheme = useUi((state) => state.setTheme);
  const setPrefs = useUi((state) => state.setPrefs);
  const frameRef = useRef<number | null>(null);
  const groupRef = useRef<HTMLDivElement>(null);
  useEffect(() => () => {
    if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
  }, []);
  const matchingSystem = theme === "system";
  const selectedMode: ThemePreviewMode | null =
    matchingSystem ? null : theme === "dark" && darkPreset === "dim" ? "dim" : theme === "dark" ? "dark" : "light";
  useLayoutEffect(() => {
    const group = groupRef.current;
    if (!group) return;
    const radios = group.querySelectorAll<HTMLElement>('[role="radio"]');
    const activeIdx = selectedMode ? THEME_MODES.findIndex((entry) => entry.mode === selectedMode) : 0;
    radios.forEach((radio, index) => {
      radio.tabIndex = index === activeIdx ? 0 : -1;
    });
  }, [selectedMode]);
  const choose = (next: ThemePreviewMode) => {
    if (next === "dim") {
      setPrefs({ darkPreset: "dim" });
      setTheme("dark");
      applyTheme("dark");
      return;
    }
    if (next === "dark" && darkPreset === "dim") setPrefs({ darkPreset: null });
    setTheme(next);
    applyTheme(next);
  };
  const toggleSystem = (on: boolean) => {
    if (on) {
      setTheme("system");
      applyTheme("system");
      return;
    }
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
    const fixed: ThemeChoice = prefersDark ? "dark" : "light";
    setTheme(fixed);
    applyTheme(fixed);
  };
  return (
    <>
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
            const group = event.currentTarget;
            const radios = [...group.querySelectorAll<HTMLElement>('[role="radio"]')];
            const currentIdx = THEME_MODES.findIndex((entry) => entry.mode === selectedMode);
            const focusedIdx = document.activeElement instanceof HTMLElement ? radios.indexOf(document.activeElement) : -1;
            const startIdx = currentIdx >= 0 ? currentIdx : focusedIdx >= 0 ? focusedIdx : 0;
            const next = THEME_MODES[(startIdx + step + THEME_MODES.length) % THEME_MODES.length];
            if (!next) return;
            choose(next.mode);
            const nextIdx = THEME_MODES.indexOf(next);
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
              selected={selectedMode === mode}
              onSelect={choose}
            />
          ))}
        </div>
      </SettingRow>
      <SettingRow title="Match system appearance" description="Follow your computer’s light or dark setting.">
        <ToggleSwitch
          checked={matchingSystem}
          onChange={toggleSystem}
          label="Match system appearance"
          className="setting-toggle-bare"
        />
      </SettingRow>
    </>
  );
}

function PresetRow({ scheme }: { scheme: "light" | "dark" }) {
  const key = scheme === "dark" ? "darkPreset" : "lightPreset";
  const value = useUi((state) => state[key]);
  const theme = useUi((state) => state.theme);
  const setPrefs = useUi((state) => state.setPrefs);
  const title = settingsLabel(scheme === "dark" ? "appearance-dark-theme" : "appearance-light-theme");
  const options = [
    { value: "", label: scheme === "dark" ? "Orbyn Dark" : "Orbyn Light" },
    ...THEME_PRESETS.filter((preset) => preset.scheme === scheme).map((preset) => ({
      value: preset.id,
      label: preset.name,
    })),
  ];
  return (
    <SettingRow title={title}>
      <NativeSelect
        ariaLabel={title}
        options={options}
        value={value ?? ""}
        onChange={(next) => {
          setPrefs({ [key]: next || null });
          applyTheme(theme);
        }}
      />
    </SettingRow>
  );
}

/** A row in Appearance that opens the theme editor page. */
function ThemeEditorRow({ open }: { open(): void }) {
  return (
    <SettingGroup>
      <SettingRow title="Theme editor" description="Edit a theme as a file or token by token">
        <NativeButton size="sm" data-theme-editor-opener onClick={open}>Edit…</NativeButton>
      </SettingRow>
    </SettingGroup>
  );
}

const colourOf = (token: string) => getComputedStyle(document.documentElement).getPropertyValue(token).trim();

function TokenRow({ label, value, save, picked }: { label: string; value: string; save(next: string): void; picked?: boolean }) {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  const [problem, setProblem] = useState<string | null>(null);
  if (seen !== value) { setSeen(value); setDraft(value); setProblem(null); }
  const commit = () => {
    const next = draft.trim();
    if (next === value) { setProblem(null); return; }
    if (!isColour(next)) { setProblem(`${label}: “${next}” is not a colour. Use #rgb, #rrggbb or rgba().`); return; }
    setProblem(null);
    save(next);
  };
  return (
    <div className={problem ? "tkn error" : "tkn"} data-picked={picked || undefined}>
      <b>{label}</b>
      <span className="swc" style={{ background: isColour(draft) ? draft.trim() : value }} aria-hidden />
      <input className="mono" aria-label={label} value={draft} spellCheck={false} aria-invalid={problem ? true : undefined}
        onChange={(event) => setDraft(event.target.value)} onBlur={commit}
        onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); commit(); } }} />
      {problem ? <small className="err" role="alert">{problem}</small> : null}
    </div>
  );
}

function ThemeEditorPage() {
  const custom = useUi((state) => state.customColors);
  const theme = useUi((state) => state.theme);
  const lightPreset = useUi((state) => state.lightPreset);
  const darkPreset = useUi((state) => state.darkPreset);
  const setPrefs = useUi((state) => state.setPrefs);
  const file = useRef<HTMLInputElement>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const [picked, setPicked] = useState<Extract<Inspected, { kind: "token" }> | null>(null);
  const [cancelled, setCancelled] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const scheme: "light" | "dark" = theme === "system" ? (window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light") : theme;
  const presetKey = scheme === "dark" ? "darkPreset" : "lightPreset";
  const presetValue = scheme === "dark" ? darkPreset : lightPreset;
  const preset = presetById(presetValue);
  const scheme_name = scheme === "dark" ? "Dark" : "Light";
  const save = (customColors: ThemeColors) => {
    setPrefs({ customColors });
    applyTheme(theme);
  };
  const exportTheme = () => {
    const url = URL.createObjectURL(new Blob([JSON.stringify({ colors: custom }, null, 2)], { type: "application/json" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = "orbyn-theme.json";
    link.click();
    URL.revokeObjectURL(url);
  };
  const startPicking = () => { setCancelled(false); setPicking(true); };
  useEffect(() => {
    if (picked) list.current?.querySelector("[data-picked]")?.scrollIntoView?.({ block: "nearest" });
  }, [picked]);
  const importTheme = async (selected: File | undefined) => {
    if (!selected) return;
    const read = readThemeFile(await selected.text());
    if ("colors" in read) { setFailure(null); save(read.colors); }
    else setFailure(`Couldn’t import ${selected.name}. ${read.error} Nothing changed.`);
    if (file.current) file.current.value = "";
  };
  return (
    <>
      <div className="set-licence-bar">
        <NativeSelect
          ariaLabel={`${scheme_name} theme`}
          options={[
            { value: "", label: `${scheme_name} theme · Orbyn ${scheme_name}` },
            ...THEME_PRESETS.filter((entry) => entry.scheme === scheme).map((entry) => ({
              value: entry.id,
              label: `${scheme_name} theme · ${entry.name}`,
            })),
          ]}
          value={presetValue ?? ""}
          onChange={(next) => {
            setPrefs({ [presetKey]: next || null });
            applyTheme(theme);
          }}
        />
        <span className="set-back-end">
          <input ref={file} type="file" accept="application/json,.json" hidden aria-label="Import theme file" onChange={(event) => void importTheme(event.target.files?.[0])} />
          <NativeButton size="sm" onClick={startPicking}>Inspect</NativeButton>
          <NativeButton size="sm" onClick={() => file.current?.click()}>Import…</NativeButton>
          <NativeButton size="sm" onClick={exportTheme}>Export…</NativeButton>
          <NativeButton size="sm" disabled={Object.keys(custom).length === 0} onClick={() => { setFailure(null); save({}); }}>Reset</NativeButton>
        </span>
      </div>
      {failure ? (
        <p className="banner banner-err" role="alert"><AlertTriangle size={14} aria-hidden />{failure}
          <NativeButton size="sm" className="set-back-end" onClick={() => file.current?.click()}>Choose another file</NativeButton></p>
      ) : null}
      {picking ? <ThemeInspectorLayer onPick={(found) => { setPicked(found); setPicking(false); }} onCancel={() => { setPicking(false); setCancelled(true); }} /> : null}
      {cancelled && !picking ? (
        <p className="banner" role="status">Nothing picked. The colours are as they were.
          <NativeButton size="sm" className="set-back-end" onClick={() => setCancelled(false)}>Dismiss</NativeButton></p>
      ) : null}
      {picked && !picking ? (
        <PickedCard found={picked} custom={picked.token in custom} onAgain={startPicking}
          onReset={() => { const { [picked.token as keyof ThemeColors]: _gone, ...rest } = custom; save(rest); }} />
      ) : null}
      <div className="tokg" ref={list}>
        {THEME_TOKENS.map(([token, label]) => (
          <TokenRow key={token} label={label} picked={picked?.token === token && !picking}
            value={custom[token] ?? preset?.colors[token] ?? displayColour(colourOf(token))}
            save={(next) => save({ ...custom, [token]: next })} />
        ))}
      </div>
    </>
  );
}

const SIZES: { key: keyof Typography; title: string; min: number; max: number }[] = [
  { key: "uiSize", title: settingsLabel("appearance-interface-size"), min: 12, max: 22 },
  { key: "chatSize", title: settingsLabel("appearance-chat-size"), min: 11, max: 22 },
  { key: "codeSize", title: settingsLabel("appearance-code-size"), min: 10, max: 22 },
  { key: "terminalSize", title: settingsLabel("appearance-terminal-size"), min: 8, max: 24 },
];

/** A free-text font name; empty means the default. */
function FontRow({ title, label, value, save }: { title: string; label: string; value: string; save(next: string): void }) {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  if (seen !== value) { setSeen(value); setDraft(value); }
  return (
    <SettingRow title={title} description="Any installed font name">
      <input aria-label={label} placeholder="Any installed font" value={draft} spellCheck={false}
        onChange={(event) => setDraft(event.target.value)} onBlur={() => { if (draft.trim() !== value) save(draft.trim()); }} />
      {value !== "" ? <NativeButton size="sm" variant="ghost" aria-label={`Reset ${label} to default`} onClick={() => { setDraft(""); save(""); }}>Reset to default</NativeButton> : null}
    </SettingRow>
  );
}

function FontRows() {
  const typography = useUi((state) => state.typography);
  const theme = useUi((state) => state.theme);
  const setPrefs = useUi((state) => state.setPrefs);
  const update = (patch: Partial<Typography>) => {
    setPrefs({ typography: { ...typography, ...patch } });
    applyTheme(theme);
  };
  return (
    <SettingGroup>
      <FontRow title={settingsLabel("appearance-interface-font")} label="Interface font" value={typography.uiFont} save={(uiFont) => update({ uiFont })} />
      <FontRow title={settingsLabel("appearance-code-font")} label="Code font" value={typography.codeFont} save={(codeFont) => update({ codeFont })} />
    </SettingGroup>
  );
}

const SIZE_DEFAULTS: Record<keyof Typography & string, number> = { uiSize: 16, chatSize: 16, codeSize: 13, terminalSize: 12 } as never;
const SIZE_NOTES: Record<string, string> = {
  uiSize: "Sidebar, settings and menus. Applied as page zoom: 16 = 100%.",
  chatSize: "Messages and tool calls",
  codeSize: "Diffs, code blocks and files",
  terminalSize: "The terminal tab",
};

function TypographyGroup() {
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
        {SIZES.map(({ key, title, min, max }) => (
          <SettingRow key={key} title={title} description={SIZE_NOTES[key]}>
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
              {typography[key] !== SIZE_DEFAULTS[key] ? (
                <NativeButton size="sm" aria-label={`Reset ${title}`} onClick={() => update({ [key]: SIZE_DEFAULTS[key] })}>Reset</NativeButton>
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

export function AppearanceSection() {
  // The Theme editor is the page `#/settings/appearance/theme-editor`; its way back is the breadcrumb (or Back to Appearance when narrow).
  const editor = useContext(SettingsSubPageContext) === "theme-editor";
  const previousEditor = useRef(editor);
  useEffect(() => {
    const returning = previousEditor.current && !editor;
    previousEditor.current = editor;
    if (!returning) return;
    document.querySelector<HTMLElement>("[data-theme-editor-opener]")?.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
    const frame = requestAnimationFrame(() => document.querySelector<HTMLElement>("[data-theme-editor-opener]")?.focus());
    return () => cancelAnimationFrame(frame);
  }, [editor]);
  const theme = useUi((state) => state.theme);
  const panelMs = useUi((state) => state.panelAnimationMs);
  const setPanelMs = useUi((state) => state.setPanelAnimationMs);
  const effortDisplay = useUi((state) => state.effortDisplay);
  const setPrefs = useUi((state) => state.setPrefs);
  const contrast = useUi((state) => state.contrast);
  const smoothing = useUi((state) => state.fontSmoothing);
  const environmentIdentification = useUi((state) => state.environmentIdentification);
  if (editor) return <ThemeEditorPage />;
  return (
    <>
      <SettingGroup>
        <ThemeChoiceRow />
      </SettingGroup>
      <TypographyGroup />
      <SettingGroup>
        <SidebarRows />
      </SettingGroup>
      <AdvancedGroup id="appearance-more" label="More appearance" summary="Fonts, theme presets, contrast, animations, and theme editor">
        <FontRows />
        <SettingGroup>
          <PresetRow scheme="light" />
          <PresetRow scheme="dark" />
          <SettingRow title={settingsLabel("appearance-contrast")} description="Stronger borders and text contrast.">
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
          {isMacClient() ? (
            <SettingRow title={settingsLabel("appearance-font-smoothing")} description="Smooth text on macOS">
              <ToggleSwitch
                checked={smoothing}
                onChange={(checked) => {
                  setPrefs({ fontSmoothing: checked });
                  applyTheme(theme);
                }}
                label="Font smoothing"
                className="setting-toggle-bare"
              />
            </SettingRow>
          ) : null}
          <SettingRow title={settingsLabel("appearance-effort-display")} description="How effort shows in the composer">
            <Segmented
              label="Effort display"
              value={effortDisplay}
              options={[
                { value: "label", label: "Name" },
                { value: "bars", label: "Bars" },
              ]}
              onChange={(next) => setPrefs({ effortDisplay: next })}
            />
          </SettingRow>
          <SettingRow
            settingId="appearance-panel-animations"
            title={settingsLabel("appearance-panel-animations")}
            description="How long the side panel takes to open. 0 turns it off."
          >
            <span className="unit-field">
              <input
                type="number"
                aria-label="Panel animations"
                min={0}
                max={MAX_PANEL_ANIMATION_MS}
                step={20}
                value={panelMs}
                onChange={(event) => {
                  const next = Number(event.target.value);
                  if (next >= 0 && next <= MAX_PANEL_ANIMATION_MS) setPanelMs(next);
                }}
              />
              <span className="t3">ms</span>
            </span>
          </SettingRow>
        </SettingGroup>
        <EnvironmentGroup />
        <SettingGroup>
          <SettingRow title={settingsLabel("appearance-environment-identification")} description="How the sidebar marks a Dev or Nightly build of this environment.">
            <Segmented
              label="Environment identification"
              value={environmentIdentification}
              options={[
                { value: "artwork", label: "Artwork" },
                { value: "pill", label: "Version pill" },
                { value: "none", label: "None" },
              ]}
              onChange={(next) => setPrefs({ environmentIdentification: next })}
            />
          </SettingRow>
        </SettingGroup>
        <ThemeEditorRow open={() => navigate({ name: "settings", section: "appearance", sub: "theme-editor" })} />
      </AdvancedGroup>
    </>
  );
}
