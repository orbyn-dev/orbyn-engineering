import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CrewExecutionPolicy } from "../../../../generated/CrewExecutionPolicy";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../../generated/ProjectCrewProfile";
import * as channel from "../crewChannelApi";
import {
  effectiveChiefWakeCeiling,
  effectiveExecutionMode,
  finiteExecutionPolicy,
  continuousExecutionPolicy,
  isSupportedExecutionPolicy,
  isUnsupportedExecutionPolicy,
} from "./crewExecutionPolicy";
import { fromWireProjectProfile, toWireProjectProfile } from "../crewProfileCodec";
import {
  buildDefaultProjectProfile,
  DEFAULT_CREW_GLOBAL,
  useCrewProfiles,
} from "../crewProfileStore";
import { sanitizeProjects } from "../crewProfileSanitize";

const GLOBAL = { ...DEFAULT_CREW_GLOBAL, turnLimit: 20 };
const UNKNOWN_POLICY = { version: 2, mode: "adaptive" } as CrewExecutionPolicy;

const baseWire = (overrides: Partial<WireProjectCrewProfile> = {}): WireProjectCrewProfile => ({
  ...toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "ready"), GLOBAL),
  ...overrides,
});

const legacyWire = (turnBudget = 20): WireProjectCrewProfile => {
  const wire = baseWire({ turn_budget: turnBudget });
  delete wire.execution_policy;
  delete wire.chief_wake_ceiling;
  return wire;
};

beforeEach(() => {
  useCrewProfiles.setState({
    global: { ...GLOBAL, roles: GLOBAL.roles.map((role) => ({ ...role })) },
    projects: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Crew execution policy and wake ceiling codec", () => {
  it("defaults new projects to continuous v1 with a 20-wake ceiling and round-trips both fields", () => {
    const profile = buildDefaultProjectProfile("p-new", GLOBAL, "ready");
    expect(profile.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(profile.chiefWakeCeiling).toBe(20);
    const wire = toWireProjectProfile(profile, GLOBAL);
    expect(wire.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(wire.chief_wake_ceiling).toBe(20);
    const parsed = fromWireProjectProfile(wire, GLOBAL);
    expect(parsed.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(parsed.chiefWakeCeiling).toBe(20);
    expect(isSupportedExecutionPolicy(parsed.executionPolicy)).toBe(true);
    expect(effectiveExecutionMode(parsed.executionPolicy)).toBe("continuous");
  });

  it("round-trips Continuous while keeping the saved turn limit, and sends Finite when switched back", () => {
    const profile = { ...buildDefaultProjectProfile("p-app", GLOBAL, "ready"), executionPolicy: continuousExecutionPolicy(), turnLimit: 20 };
    const continuous = toWireProjectProfile(profile, GLOBAL);
    expect(continuous.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(continuous.turn_budget).toBe(20);
    expect(continuous.chief_wake_ceiling).toBe(20);
    const parsed = fromWireProjectProfile(continuous, GLOBAL);
    expect(parsed.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(effectiveExecutionMode(parsed.executionPolicy)).toBe("continuous");
    expect(toWireProjectProfile({ ...parsed, executionPolicy: finiteExecutionPolicy() }, GLOBAL).execution_policy).toEqual({ version: 1, mode: "finite" });
  });

  it("reads a missing policy/ceiling as legacy: Finite, ceiling follows the saved turn limit, omitted policy and ceiling pin on save", () => {
    const parsed = fromWireProjectProfile(legacyWire(20), GLOBAL);
    expect(parsed.executionPolicy).toBeUndefined();
    expect(parsed.chiefWakeCeiling).toBeUndefined();
    expect(effectiveExecutionMode(parsed.executionPolicy)).toBe("finite");
    expect(effectiveChiefWakeCeiling(parsed, 20)).toBe(20);
    const pinned = toWireProjectProfile(parsed, GLOBAL);
    expect("execution_policy" in pinned).toBe(false);
    expect(pinned.chief_wake_ceiling).toBe(20);
    expect(pinned.turn_budget).toBe(20);
    // A legacy turn limit of 40 is the effective ceiling until a save pins it.
    const forty = fromWireProjectProfile(legacyWire(40), GLOBAL);
    expect(effectiveChiefWakeCeiling(forty, 40)).toBe(40);
    expect(toWireProjectProfile(forty, GLOBAL).chief_wake_ceiling).toBe(40);
    // Once pinned, later turn-limit changes do not move the ceiling.
    const pinnedThenChanged = { ...forty, chiefWakeCeiling: 20, turnLimit: 60 };
    expect(effectiveChiefWakeCeiling(pinnedThenChanged, 60)).toBe(20);
    const moved = toWireProjectProfile(pinnedThenChanged, GLOBAL);
    expect(moved.chief_wake_ceiling).toBe(20);
    expect(moved.turn_budget).toBe(60);
  });

  it("preserves an unknown saved policy raw, runs Finite, and omits it on other saves without resetting saved limits", () => {
    const wire = baseWire({ execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: 31, turn_budget: 40 });
    const parsed = fromWireProjectProfile(wire, GLOBAL);
    expect(parsed.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(isUnsupportedExecutionPolicy(parsed.executionPolicy)).toBe(true);
    expect(effectiveExecutionMode(parsed.executionPolicy)).toBe("finite");
    expect(parsed.chiefWakeCeiling).toBe(31);
    const saved = toWireProjectProfile({ ...parsed, chiefWakeCeiling: 45, turnLimit: 60 }, GLOBAL);
    expect("execution_policy" in saved).toBe(false);
    expect(saved.chief_wake_ceiling).toBe(45);
    expect(saved.turn_budget).toBe(60);
    // A version-1 policy with an unknown mode is also unsupported, not coerced.
    const unknownMode = { version: 1, mode: "turbo" } as CrewExecutionPolicy;
    expect(isUnsupportedExecutionPolicy(unknownMode)).toBe(true);
    expect(toWireProjectProfile({ ...parsed, executionPolicy: unknownMode }, GLOBAL)).not.toHaveProperty("execution_policy");
  });

  it("keeps default continuous/20 eligible for global defaults but marks finite, unknown or ceiling overrides as overrides on reload", () => {
    const defaultWire = baseWire({ turn_budget: 20 });
    expect(fromWireProjectProfile(defaultWire, GLOBAL).useGlobalDefaults).toBe(true);
    const wire = baseWire({
      execution_policy: continuousExecutionPolicy(),
      chief_wake_ceiling: 31,
      turn_budget: 20,
    });
    const inherited = fromWireProjectProfile(wire, GLOBAL);
    expect(inherited.useGlobalDefaults).toBe(false);
    const saved = toWireProjectProfile(inherited, GLOBAL);
    expect(saved.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(saved.chief_wake_ceiling).toBe(31);
    const ceilingOnly = fromWireProjectProfile(baseWire({ turn_budget: 20, chief_wake_ceiling: 31 }), GLOBAL);
    expect(ceilingOnly.useGlobalDefaults).toBe(false);
    const finiteOverride = fromWireProjectProfile(baseWire({ turn_budget: 20, execution_policy: finiteExecutionPolicy(), chief_wake_ceiling: 20 }), GLOBAL);
    expect(finiteOverride.useGlobalDefaults).toBe(false);
    expect(finiteOverride.executionPolicy).toEqual({ version: 1, mode: "finite" });
    const unknown = fromWireProjectProfile({ ...wire, execution_policy: UNKNOWN_POLICY }, GLOBAL);
    expect(unknown.useGlobalDefaults).toBe(false);
    expect(unknown.executionPolicy).toEqual(UNKNOWN_POLICY);
  });

  it("preserves saved values above any UI range and drops invalid zero/negative ceilings", () => {
    const high = fromWireProjectProfile(baseWire({ chief_wake_ceiling: 500 }), GLOBAL);
    expect(high.chiefWakeCeiling).toBe(500);
    expect(toWireProjectProfile(high, GLOBAL).chief_wake_ceiling).toBe(500);
    expect(effectiveChiefWakeCeiling({ chiefWakeCeiling: 500, turnLimit: 20 }, 20)).toBe(500);
    const zero = fromWireProjectProfile(baseWire({ chief_wake_ceiling: 0 }), GLOBAL);
    expect(zero.chiefWakeCeiling).toBeUndefined();
    expect(effectiveChiefWakeCeiling(zero, 20)).toBe(20);
  });

  it("keeps unknown policy and positive ceiling through local sanitize/rehydration; invalid shapes are dropped", () => {
    const clean = sanitizeProjects(
      {
        "p-app": {
          ...buildDefaultProjectProfile("p-app", GLOBAL, "ready"),
          executionPolicy: UNKNOWN_POLICY,
          chiefWakeCeiling: 31,
        },
        "p-zero": {
          ...buildDefaultProjectProfile("p-zero", GLOBAL, "ready"),
          chiefWakeCeiling: 0,
          executionPolicy: { version: 2 },
        },
      },
      GLOBAL,
      ["npm test"],
      () => "default",
    );
    expect(clean["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(clean["p-app"]?.chiefWakeCeiling).toBe(31);
    expect(clean["p-zero"]?.chiefWakeCeiling).toBeUndefined();
    expect(clean["p-zero"]?.executionPolicy).toBeUndefined();
  });
});

describe("Crew profile store policy/ceiling persistence", () => {
  it("omits an unsupported policy on save while sending the new ceiling and turn limit, then keeps the stored unknown policy", async () => {
    const unknown = fromWireProjectProfile(baseWire({ execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: 20, turn_budget: 20 }), GLOBAL);
    useCrewProfiles.setState({ projects: { "p-app": unknown } });
    const captured: WireProjectCrewProfile[] = [];
    vi.spyOn(channel, "putProjectCrewProfile").mockImplementation(async (_projectId, body) => {
      captured.push(body);
      return { ...body, project_id: "p-app", execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: body.chief_wake_ceiling ?? 20 } as WireProjectCrewProfile;
    });
    useCrewProfiles.getState().saveProjectProfile("p-app", { ...unknown, chiefWakeCeiling: 24, turnLimit: 40 });
    await vi.waitFor(() => expect(captured).toHaveLength(1));
    const body = captured[0]!;
    expect("execution_policy" in body).toBe(false);
    expect(body.chief_wake_ceiling).toBe(24);
    expect(body.turn_budget).toBe(40);
    await vi.waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(24));
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(useCrewProfiles.getState().projects["p-app"]?.turnLimit).toBe(40);
  });
});
