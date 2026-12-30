import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { useBotSessionFocus } from "../../bot-faces";
import { CrewHome } from "../CrewHome";
import { useCrewProfiles } from "../crewProfileStore";

const VIEWPORT_WIDTHS = [320, 390, 420, 421, 599, 600, 640, 1400] as const;
const UI_SIZES = [14, 16, 18, 20] as const;

const makeProject = (id: string, name: string, is_git = true): Project => ({
  id,
  name,
  path: `/fixture/${id}`,
  trusted: true,
  is_git,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
});

const MANY_PROJECTS: Project[] = [
  makeProject("p-app", "orbyn-engineering-app"),
  makeProject("p-site", "marketing-site"),
  makeProject("p-sdk", "vendor-sdk-with-a-rather-long-repository-name-for-layout"),
];

const setUiScale = (uiSize: (typeof UI_SIZES)[number]) => {
  const zoom = uiSize / 16;
  document.documentElement.style.setProperty("zoom", zoom === 1 ? "" : String(zoom));
  useUi.setState((state) => ({ typography: { ...state.typography, uiSize } }));
};

let initialZoom = "";
let initialUiSize = 16;

beforeEach(() => {
  initialZoom = document.documentElement.style.getPropertyValue("zoom");
  initialUiSize = useUi.getState().typography.uiSize;
  const mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/team";
  useConnection.setState({ crewPreview: true, remote: false });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useBotSessionFocus.getState().clear();
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: { data: MANY_PROJECTS, error: null, loading: false },
    threads: {},
  });
});

afterEach(() => {
  setViewportWidth(1200);
  if (initialZoom) document.documentElement.style.setProperty("zoom", initialZoom);
  else document.documentElement.style.removeProperty("zoom");
  useUi.setState((state) => ({ typography: { ...state.typography, uiSize: initialUiSize } }));
  vi.restoreAllMocks();
});

describe("UX-614 & UX-616: Crew header wrapping, title readability, and recovery picker", () => {
  it.each(VIEWPORT_WIDTHS.flatMap((width) => UI_SIZES.map((uiSize) => ({ width, uiSize }))))(
    "keeps full Project Crew heading, Add bot state, and single recovery picker contract at $width px / UI $uiSize",
    ({ width, uiSize }) => {
      setViewportWidth(width);
      setUiScale(uiSize);

      const { unmount } = render(<CrewHome initialTab="team" initialProjectId="mock-missing" />);
      const heading = screen.getByRole("heading", { level: 1, name: "Project Crew" });
      expect(heading).toHaveTextContent("Project Crew");
      expect(heading).toHaveAttribute("data-page-title");

      const addBot = screen.getByRole("button", { name: "+ Add bot" });
      expect(addBot).toBeDisabled();

      if (width < 600) expect(screen.getByRole("link", { name: "Back to threads" })).toBeInTheDocument();
      else expect(screen.queryByRole("link", { name: "Back to threads" })).toBeNull();

      const header = document.querySelector(".ch-header") as HTMLElement;
      const panel = screen.getByRole("tabpanel");
      const headerPicker = within(header).getByRole("button", { name: "Project" });
      expect(headerPicker).toHaveTextContent("Select a project");

      if (width <= 420) {
        const recoveryPicker = within(panel).getByRole("button", { name: "Project" });
        expect(recoveryPicker).toHaveTextContent("Select a project");
      } else {
        expect(within(panel).queryByRole("button", { name: "Project" })).toBeNull();
        expect(screen.getAllByRole("button", { name: "Project" })).toHaveLength(1);
      }

      // Verify clean DOM/tab order: heading group precedes Add bot action.
      expect(
        headerPicker.compareDocumentPosition(addBot) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
      unmount();
    },
  );

  it.each([
    { label: "zero projects", projects: [] as Project[], initialProjectId: undefined, expectedLabel: "No projects", pickerDisabled: true, addBotDisabled: true },
    { label: "one project", projects: [MANY_PROJECTS[0]!], initialProjectId: undefined, expectedLabel: "orbyn-engineering-app", pickerDisabled: false, addBotDisabled: false },
    { label: "multiple projects", projects: MANY_PROJECTS, initialProjectId: "p-app", expectedLabel: "orbyn-engineering-app", pickerDisabled: false, addBotDisabled: false },
    { label: "long-named project", projects: [MANY_PROJECTS[2]!], initialProjectId: "p-sdk", expectedLabel: "vendor-sdk-with-a-rather-long-repository-name-for-layout", pickerDisabled: false, addBotDisabled: false },
    { label: "unavailable project", projects: MANY_PROJECTS, initialProjectId: "mock-missing", expectedLabel: "Select a project", pickerDisabled: false, addBotDisabled: true },
  ])(
    "handles $label cleanly at 421 px and 600 px under UI size 20",
    ({ projects, initialProjectId, expectedLabel, pickerDisabled, addBotDisabled }) => {
      setUiScale(20);
      useWorkspace.setState({ projects: { data: projects, error: null, loading: false } });

      for (const width of [421, 600] as const) {
        setViewportWidth(width);
        const { unmount } = render(<CrewHome initialTab="team" initialProjectId={initialProjectId} />);
        expect(screen.getByRole("heading", { level: 1, name: "Project Crew" })).toBeVisible();
        const picker = within(document.querySelector(".ch-header") as HTMLElement).getByRole("button", {
          name: "Project",
        });
        expect(picker).toHaveTextContent(expectedLabel);
        if (pickerDisabled) expect(picker).toBeDisabled();
        else expect(picker).toBeEnabled();

        const addBot = screen.getByRole("button", { name: "+ Add bot" });
        if (addBotDisabled) expect(addBot).toBeDisabled();
        else expect(addBot).toBeEnabled();
        unmount();
      }
    },
  );

  it.each([421, 600] as const)(
    "opens and selects from the header recovery picker via keyboard and pointer at %i px / UI 20",
    async (width) => {
      setViewportWidth(width);
      setUiScale(20);
      const user = userEvent.setup();
      render(<CrewHome initialTab="team" initialProjectId="mock-missing" />);

      const addBot = screen.getByRole("button", { name: "+ Add bot" });
      expect(addBot).toBeDisabled();

      const header = document.querySelector(".ch-header") as HTMLElement;
      const picker = within(header).getByRole("button", { name: "Project" });
      picker.focus();
      await user.keyboard("{Enter}");
      expect(screen.getByRole("listbox", { name: "Project" })).toBeVisible();
      await user.keyboard("{Escape}");
      expect(screen.queryByRole("listbox", { name: "Project" })).toBeNull();
      expect(picker).toHaveFocus();

      await user.click(picker);
      await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "marketing-site" }));

      expect(window.location.hash).toBe("#/crew/team?project=p-site");
      await waitFor(() => expect(screen.queryByText(/This project is unavailable/)).toBeNull());
      expect(screen.getByRole("button", { name: "+ Add bot" })).toBeEnabled();
      expect(screen.queryByRole("listbox", { name: "Project" })).toBeNull();
    },
  );
});
