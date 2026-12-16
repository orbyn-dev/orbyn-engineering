//! Resolve Orbyn's model and variant selection into the model reference OpenCode's SDK takes.
//! OpenCode persists a model as `{id, providerID, variant}`; the variant is the model's own
//! `variants` entry. A variant the chosen model does not offer is refused, never dropped.

import { compactModelParams } from "./server.mjs";

const hostError = (name, message, kind) => Object.assign(new Error(message), { name, kind });

function variantIds(model) {
  return (model?.variants ?? []).map((variant) => (typeof variant === "string" ? variant : variant?.id)).filter(Boolean);
}

const listModels = async (server, cwd) => {
  try {
    const reply = await server.client.model.list(cwd ? { location: { directory: cwd } } : {});
    return Array.isArray(reply?.data) ? reply.data : undefined;
  } catch {
    return undefined;
  }
};

async function validatedVariant(server, ref, effort, cwd) {
  const models = await listModels(server, cwd);
  if (!models) {
    throw hostError("UnsupportedOption", `OpenCode could not list models to validate variant "${effort}".`, "unsupported");
  }
  const matched = models.find((m) => m.providerID === ref.providerID && [m.id, m.modelID].includes(ref.id));
  if (!matched || !variantIds(matched).includes(effort)) {
    throw hostError("UnsupportedOption", `OpenCode offers no variant "${effort}" for "${ref.providerID}/${ref.id}".`, "unsupported");
  }
  return effort;
}

/** The `{id, providerID, variant?}` model reference for a session open, or undefined for the default model. */
export async function resolveModelRef(server, options = {}, cwd) {
  const requested = options.model;
  const effort = typeof options.effort === "string" ? options.effort.trim() : "";
  if (requested === undefined || requested === null || requested === "") {
    if (effort && effort !== "default") {
      throw hostError("UnsupportedOption", "A variant needs a model. Choose a model before setting a variant.", "invalid_request");
    }
    return undefined;
  }
  if (typeof requested === "object") {
    const ref = { id: requested.id ?? requested.modelID, providerID: requested.providerID };
    if (!ref.id || !ref.providerID) {
      throw hostError("UnsupportedOption", "OpenCode needs both a provider and a model.", "invalid_request");
    }
    if (effort && effort !== "default") ref.variant = await validatedVariant(server, ref, effort, cwd);
    else if (typeof requested.variant === "string" && requested.variant) ref.variant = requested.variant;
    return ref;
  }
  if (typeof requested !== "string") {
    throw hostError("UnsupportedOption", "OpenCode model must be a provider/model string.", "invalid_request");
  }
  const compact = compactModelParams(requested);
  if (!compact) {
    throw hostError("UnsupportedOption", `OpenCode model "${requested}" is not a provider/model id.`, "invalid_request");
  }
  // Resolve against the live list so the provider, model id and variants are real.
  const models = await listModels(server, cwd);
  if (!models) {
    if (effort && effort !== "default") {
      throw hostError("UnsupportedOption", `OpenCode could not list models to validate variant "${effort}".`, "unsupported");
    }
    return { id: compact.modelID, providerID: compact.providerID };
  }
  const matched = models.find(
    (m) => m.providerID === compact.providerID && [m.id, m.modelID].some((id) => id === compact.modelID || id === requested),
  );
  if (!matched) {
    throw hostError("UnsupportedOption", `OpenCode does not offer model "${requested}".`, "unsupported");
  }
  const ref = { id: matched.modelID ?? matched.id, providerID: matched.providerID ?? compact.providerID };
  if (effort && effort !== "default") {
    if (!variantIds(matched).includes(effort)) {
      throw hostError("UnsupportedOption", `OpenCode offers no variant "${effort}" for "${requested}".`, "unsupported");
    }
    ref.variant = effort;
  }
  return ref;
}
