/** The push editor's fixed sentences and the checks the client makes before it sends anything. */

export const PUSH_LIMIT = 4_000;
export const PUSH_INVALID = "The payload must be a JSON object with an aps object.";
export const PUSH_REFUSED = "The simulator did not accept the notification.";

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The service's cap counts characters, not UTF-16 units. */
export const pushLength = (payload: string): number => [...payload].length;

/** `{ "aps": { ... } }`: an object with an `aps` object. Anything else is refused before a request. */
export function validPushPayload(payload: string): boolean {
  try {
    const value: unknown = JSON.parse(payload);
    return isObject(value) && isObject(value.aps);
  } catch {
    return false;
  }
}
