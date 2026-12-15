import { engineEndpoints } from "./endpoints/engines.ts";
import { projectEndpoints } from "./endpoints/projects.ts";
import { threadEndpoints } from "./endpoints/threads.ts";
import type { JsonValue } from "./types";

export {
  ApiFailure,
  attachmentBlob,
  authHeaders,
  failureFrom,
  NETWORK_ERROR,
  request,
  setSlowRequestHandler,
  setUnauthorizedHandler,
  type RequestOptions,
} from "./endpoints/transport.ts";

export const api = {
  ...threadEndpoints,
  ...projectEndpoints,
  ...engineEndpoints,
};

export type { JsonValue };
