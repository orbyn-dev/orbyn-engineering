import { useId, useMemo, useState, type MutableRefObject } from "react";
import type { Thread } from "../../../../api/types";
import { useAsync } from "../../../../lib/useAsync";
import { triggerAt } from "../../../../product/composer/skillMention";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import type { CrewMentionBot } from "../../crew/useComposerCrew";
import { MENU_ROWS } from "../composerConstants";
import type { Suggestion } from "../input/MentionMenu";
import { loadSuggestions, pickResult } from "../input/suggestions";

export function useComposerSuggestions({
  thread,
  draft,
  caret,
  crewMode,
  mentionBots,
  caretAfterEdit,
  setCaret,
  runLocal,
}: {
  thread: Thread;
  draft: string;
  caret: number;
  crewMode: string;
  mentionBots: readonly CrewMentionBot[];
  caretAfterEdit: MutableRefObject<number | null>;
  setCaret: (caret: number) => void;
  runLocal: (text: string) => boolean;
}) {
  const skillsInSlash = useUi((state) => state.skillsInSlashMenu);
  const setDraft = useUi((state) => state.setDraft);
  const addChips = useComposerChips((state) => state.addMany);
  const [highlight, setHighlight] = useState(0);
  const [menuDismissed, setMenuDismissed] = useState(false);

  const trigger = menuDismissed ? null : triggerAt(draft, caret);
  const suggestId = useId();
  const mentionKey = mentionBots.map((bot) => `${bot.id}:${bot.name}:${bot.role}`).join(",");
  const lookupKey = trigger
    ? `${thread.id}:${crewMode}:${mentionKey}:${trigger.char}:${trigger.query}`
    : `${thread.id}:idle`;
  const lookup = useAsync<Suggestion[]>(
    lookupKey,
    (signal) => loadSuggestions(trigger, thread, skillsInSlash, signal, mentionBots),
    { enabled: trigger !== null },
  );
  const matches = useMemo(() => (trigger ? (lookup.data ?? []).slice(0, MENU_ROWS) : []), [trigger, lookup.data]);
  const menuOpen = matches.length > 0;
  const suggestOpen =
    trigger !== null && (menuOpen || lookup.status === "loading" || lookup.status === "ready" || lookup.status === "error");
  const active = Math.min(highlight, Math.max(matches.length - 1, 0));
  const activeOptionId = menuOpen && matches[active] ? `${suggestId}-opt-${active}` : undefined;

  const pick = (suggestion: Suggestion) => {
    if (!trigger) return;
    if (runLocal(`/${suggestion.value}`)) return;
    const picked = pickResult(draft, caret, trigger, suggestion);
    if (picked.chip) addChips(thread.id, [picked.chip]);
    setDraft(thread.id, picked.text);
    setCaret(picked.caret);
    caretAfterEdit.current = picked.caret;
  };

  return {
    trigger,
    suggestId,
    status: lookup.status,
    matches,
    menuOpen,
    suggestOpen,
    active,
    activeOptionId,
    setHighlight,
    setMenuDismissed,
    pick,
  };
}
