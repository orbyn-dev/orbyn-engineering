import { engineEndpoints } from "./endpoints/engines.ts";
import { forgeIdentityEndpoints } from "./endpoints/forgeIdentities.ts";
import { harnessEndpoints } from "./endpoints/harness.ts";
import { pluginEndpoints } from "./endpoints/plugins.ts";
import { projectEndpoints } from "./endpoints/projects.ts";
import { threadEndpoints } from "./endpoints/threads.ts";
import { voiceEndpoints } from "./endpoints/voice.ts";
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
  ...forgeIdentityEndpoints,
  ...harnessEndpoints,
  ...pluginEndpoints,
  ...voiceEndpoints,
};

export type { JsonValue };
