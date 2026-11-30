import { useConnection } from "../../../../product/state/connection";

/**
 * Whether the service runs with Crew Preview on, from the info the app already reads at start (`crew_preview`, present only when
 * on). Shell surfaces use this, never a Crew route: with Preview off a Crew route answers 404, which the browser logs as an error.
 * Not on until the info says on, so a read that is loading, failed or not yet answered shows nothing.
 */
export const useCrewFlag = (): boolean => useConnection((state) => state.crewPreview === true);

/**
 * What the connection info answered about Crew Preview: `true` or `false` once it answered, `null` until then. A surface that must
 * tell "not known yet" from "off" reads this one, so an unresolved Crew is never drawn as an off Crew.
 *
 * Named apart from the Crew Preview route read (`approvals/useCrew.ts`), which the front door also exports as `useCrewPreview`:
 * one name for the connection's answer and the route's answer at once is how a surface ends up reading the wrong one.
 */
export const useCrewPreviewKnown = (): boolean | null => useConnection((state) => state.crewPreview);
