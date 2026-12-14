import { engineEndpoints } from "./endpoints/engines";
import { projectEndpoints } from "./endpoints/projects";
import { threadEndpoints } from "./endpoints/threads";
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
} from "./endpoints/transport";

export const api = {
  ...threadEndpoints,
  ...projectEndpoints,
  ...engineEndpoints,
};

export type { JsonValue };
