# Provider methods (R4): what each of the 15 is

The 15 methods of the T3 provider contract (parity row R4), each as built, refused with an issue, or excluded by the settled
account and credential scope (engines keep their own login; Orbyn takes no account handoff, no credits). Evidence names the
spec or test that exercises it. The live ACP registry is a third-party download, so the install specs use a fixture registry.

| # | Method | State | Evidence |
| --- | --- | --- | --- |
| 1 | uploadFeedback | Built: `POST /api/engines/{id}/feedback` | `web/e2e/real/provider-feedback.spec.ts` (real service) |
| 2 | auth start | Excluded: managed authentication; the engine's own CLI signs in (I32, #175) | none by design |
| 3 | auth complete | Excluded: as above | none by design |
| 4 | auth respond | Excluded: as above | none by design |
| 5 | auth cancel | Excluded: as above | none by design |
| 6 | auth logout | Excluded: as above | none by design |
| 7 | auth subscribe | Excluded: as above | none by design |
| 8 | consumeResetCredit | Excluded: credit redemption (J15, #178 does not reverse the exclusion) | none by design |
| 9 | chatgpt reconnect-profile | Excluded: account handoff | none by design |
| 10 | chatgpt import-profile | Excluded: account handoff | none by design |
| 11 | chatgpt handoff.subscribe | Excluded: account handoff | none by design |
| 12 | install start | Built: ACP registry install and recommended-engine install (`POST /api/engines/{id}/install-recommended`, the registry's Install) | `web/e2e/real/registry.spec.ts` (fixture registry: found, installed as a provider, kept in its history `GET /api/engines/{id}/installs`) |
| 13 | install cancel | Refused, recorded: no cancel of a running install (#176, closed) | not a gap |
| 14 | install subscribe | Built: `GET /api/engines/update-events` SSE reports each `EngineUpdateProgress` while an update or an ACP install runs | `crates/orbynd/tests/service_routes/service.rs` `engine_update_progress_is_an_event_stream`; core tests `an_update_reports_each_installer_line_while_it_runs` and `a_dropped_update_still_finishes_for_its_listeners` (`crates/orbyn-core/src/agents/engines/tests/mod.rs`) |
| 15 | install remove | Built: the registry's Remove, one history row | `web/e2e/real/registry.spec.ts` (removed, then the history reads `remove`, `install`) |

Not covered, and why: an install from the live registry (a download from a third party: the owner's call) and a real engine
install on a clean machine (I38/I39 are Windows rows on the owner list).
