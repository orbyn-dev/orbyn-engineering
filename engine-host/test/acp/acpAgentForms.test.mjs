import assert from "node:assert/strict";
import { test } from "node:test";
import { acpModelCatalog, parseElicitationForm } from "../../src/families/acp.mjs";
import { acpAgentHooks } from "../../src/families/acpAgents.mjs";

// Per-agent units. The elicitation shapes and the model/config cases come from T3 Code's
// provider-acp-registry droidAcp/ompAcp and provider-acp runtimeModel tests (MIT, Copyright (c)
// 2026 T3 Tools Inc., commit 9168ca73d02003557725430b515b44e1551544af); the Kiro cases mirror
// packages/provider-kiro/src/server/{acpSupport,status}.ts and live Kiro 2.3x sessions. Nothing
// here is a recorded transcript; test/fixtures/kiro/ holds those.

const WORKSPACE = "/work";

// ---------------------------------------------------------------------------------------------
// Droid and OMP elicit forms.
// ---------------------------------------------------------------------------------------------

const droidField = (id, title, description, options) => ({
  type: "string",
  title,
  description,
  oneOf: options.map(([value, label]) => ({ const: value, title: label })),
});

function droidSchema({ extra = {}, required = ["question_1"] } = {}) {
  return {
    type: "object",
    properties: {
      question_1: droidField("question_1", "Fixture choice", "Which fixture choice?", [
        ["option_1", "First fixture choice"],
        ["option_2", "Second fixture choice"],
        ["other", "Other"],
      ]),
      question_1_other: { type: "string" },
      ...extra,
    },
    required,
  };
}

test("droid: a complete form asks the choices without the companion and restores it for other", () => {
  const hooks = acpAgentHooks("droid");
  const form = hooks.extractElicitationForm({ mode: "form", requestedSchema: droidSchema() });
  assert.ok(form);
  assert.deepEqual(form.questions, [
    {
      id: "question_1",
      header: "Fixture choice",
      question: "Which fixture choice?",
      options: [
        { label: "First fixture choice", description: "First fixture choice", value: "option_1" },
        { label: "Second fixture choice", description: "Second fixture choice", value: "option_2" },
      ],
    },
  ]);
  assert.deepEqual(form.respond({ question_1: "option_2" }), {
    action: "accept",
    content: { question_1: "option_2" },
  });
  // The client already offers custom answers, so the hidden *_other companion comes back with
  // the choice set to "other" (T3's extractDroidElicitationForm).
  assert.deepEqual(form.respond({ question_1: "A fixture answer" }), {
    action: "accept",
    content: { question_1: "other", question_1_other: "A fixture answer" },
  });
  assert.deepEqual(form.respond({ question_1: "   " }), { action: "cancel" });
  assert.deepEqual(form.respond({}), { action: "cancel" });
});

test("droid: an attachment suffix on a selected choice stays with the custom text", () => {
  const form = acpAgentHooks("droid").extractElicitationForm({ mode: "form", requestedSchema: droidSchema() });
  assert.ok(form);
  assert.deepEqual(
    form.respond({ question_1: 'option_1\n\nAttached image "shot.png": "file:///tmp/shot.png"' }),
    {
      action: "accept",
      content: {
        question_1: "other",
        question_1_other: 'First fixture choice\n\nAttached image "shot.png": "file:///tmp/shot.png"',
      },
    },
  );
});

test("droid: incomplete or foreign forms return undefined so the generic parser applies", () => {
  const hooks = acpAgentHooks("droid");
  const fallback = (schema) => parseElicitationForm(schema, "The agent asks a question.");
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({
        extra: { question_2: droidField("question_2", "Second", "Second?", [["option_1", "One"], ["other", "Other"]]) },
        required: ["question_1", "question_2"],
      }),
    }),
    undefined,
    "a form missing question_2's companion is not a complete Droid form",
  );
  assert.ok(
    fallback(
      droidSchema({
        extra: { question_2: droidField("question_2", "Second", "Second?", [["option_1", "One"], ["other", "Other"]]) },
        required: ["question_1", "question_2"],
      }),
    ),
    "the generic parser can still show it",
  );
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({ required: [] }),
    }),
    undefined,
    "Droid requires every question it asks",
  );
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({ extra: { free_text: { type: "string" } } }),
    }),
    undefined,
    "an unknown property is not hidden by Droid's form parser",
  );
  assert.equal(
    hooks.extractElicitationForm({ mode: "form", requestedSchema: { properties: {}, required: [] } }),
    undefined,
  );
  assert.equal(hooks.extractElicitationForm({ mode: "url", requestedSchema: droidSchema() }), undefined);
});

const ompField = (title, description, options) => ({
  type: "string",
  title,
  ...(description === undefined ? {} : { description }),
  oneOf: options.map(([value, label, detail]) => ({
    const: value,
    title: label,
    ...(detail === undefined ? {} : { description: detail }),
  })),
});

function ompSchema({ extra = {} } = {}) {
  return {
    type: "object",
    properties: {
      q1: ompField("Which OMP fixture?", "Fixture header", [
        ["alpha", "Alpha", "The first fixture option"],
        ["beta", "Beta"],
      ]),
      q1__other: { type: "string", title: "Other (type your own)" },
      ...extra,
    },
  };
}

test("omp: a complete form uses the question title and stores custom answers under __other", () => {
  const form = acpAgentHooks("omp").extractElicitationForm({ mode: "form", requestedSchema: ompSchema() });
  assert.ok(form);
  assert.deepEqual(form.questions, [
    {
      id: "q1",
      header: "Fixture header",
      question: "Which OMP fixture?",
      options: [
        { label: "Alpha", value: "alpha", description: "The first fixture option" },
        { label: "Beta", value: "beta", description: "Beta" },
      ],
    },
  ]);
  assert.deepEqual(form.respond({ q1: "beta" }), { action: "accept", content: { q1: "beta" } });
  assert.deepEqual(form.respond({ q1: "OMP custom answer" }), {
    action: "accept",
    content: { q1__other: "OMP custom answer" },
  });
  assert.deepEqual(form.respond({ q1: "  " }), { action: "cancel" });
  assert.deepEqual(form.respond({}), { action: "cancel" });
});

test("omp: incomplete or foreign forms return undefined so the generic parser applies", () => {
  const hooks = acpAgentHooks("omp");
  const withoutCompanion = ompSchema();
  delete withoutCompanion.properties.q1__other;
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: withoutCompanion }), undefined);
  assert.ok(
    parseElicitationForm(withoutCompanion, "The agent asks a question."),
    "the generic parser handles a form OMP's parser does not recognize",
  );
  assert.equal(
    hooks.extractElicitationForm({ mode: "form", requestedSchema: ompSchema({ extra: { other: { type: "string" } } }) }),
    undefined,
    "unknown fields are not hidden",
  );
  const wrongCompanion = ompSchema();
  wrongCompanion.properties.q1__other.title = "Something else";
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: wrongCompanion }), undefined);
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: { properties: {} } }), undefined);
});

// ---------------------------------------------------------------------------------------------
// Kimi tool calls.
// ---------------------------------------------------------------------------------------------

test("kimi: streamed JSON arguments leave the bare tool name for a permission frame", () => {
  const normalize = acpAgentHooks("kimi").normalizeToolCall;
  assert.equal(typeof normalize, "function");
  const toolCall = { toolCallId: "t1", title: 'delegate_task: {"mode":"async","task":"Ru', kind: "other" };
  assert.deepEqual(normalize(toolCall), { ...toolCall, title: "delegate_task" });
  assert.deepEqual(normalize({ ...toolCall, title: 'delegate_task: {"mode":"async","task":"Ru...cho child-result-42\'"}' }), {
    ...toolCall,
    title: "delegate_task",
  });
  // Only a bare name or a JSON opening brace is a Kimi-style title; built-ins keep their prose.
  assert.equal(normalize({ ...toolCall, title: "delegate_task" }).title, "delegate_task");
  assert.equal(normalize({ ...toolCall, title: "Read File" }).title, "Read File");
  assert.equal(normalize({ ...toolCall, title: "html_render:" }).title, "html_render:");
  assert.deepEqual(normalize({ toolCallId: "t2" }), { toolCallId: "t2" });
});

// ---------------------------------------------------------------------------------------------
// Model catalogs: Mistral Vibe per-model thinking levels, GLM/Kimi bare names.
// ---------------------------------------------------------------------------------------------

const vibeModels = [
  { value: "mistral-large-4-0-3", name: "mistral-large-4-0-3" },
  { value: "mistral-medium-3.5", name: "mistral-medium-3.5" },
];

function vibeSetup(currentModel, levels, currentLevel = "high") {
  return {
    configOptions: [
      { id: "model", name: "Model", category: "model", type: "select", currentValue: currentModel, options: vibeModels },
      {
        id: "thinking",
        name: "Thinking",
        category: "thinking",
        type: "select",
        currentValue: currentLevel,
        options: levels.map((value) => ({ value, name: value })),
      },
    ],
  };
}

test("mistral-vibe: the thinking levels belong to the session's model, not every model", () => {
  const large = acpModelCatalog(vibeSetup("mistral-large-4-0-3", ["low", "medium", "high"]), "mistral-vibe");
  assert.deepEqual(
    large.models.map((model) => [model.id, model.efforts.map((effort) => effort.id), model.defaultEffort]),
    [
      ["mistral-large-4-0-3", ["low", "medium", "high"], "high"],
      ["mistral-medium-3.5", [], undefined],
    ],
  );
  const medium = acpModelCatalog(
    vibeSetup("mistral-medium-3.5", ["off", "high"], "high"),
    "mistral-vibe",
  );
  assert.deepEqual(
    medium.models.map((model) => [model.id, model.efforts.map((effort) => effort.id)]),
    [
      ["mistral-large-4-0-3", []],
      ["mistral-medium-3.5", ["off", "high"]],
    ],
  );
  // The category is still recognized for any agent (it was already generic); the quirk is the
  // per-model scope above.
  assert.deepEqual(
    acpModelCatalog(vibeSetup("mistral-large-4-0-3", ["low", "high"]), "default").models[1].efforts.map(
      (effort) => effort.id,
    ),
    ["low", "high"],
  );
});

test("glm and kimi: bare model names are their ids and supportsReasoningEffort false drops efforts", () => {
  const setup = {
    configOptions: [
      {
        id: "model",
        name: "Model",
        category: "model",
        type: "select",
        currentValue: "glm-4.7",
        options: [{ value: "glm-4.7" }, { value: "kimi-k3" }],
      },
      {
        id: "effort",
        name: "Effort",
        category: "thought_level",
        type: "select",
        currentValue: "high",
        options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }],
      },
    ],
    models: {
      availableModels: [
        { modelId: "glm-4.7", name: "", _meta: { supportsReasoningEffort: false } },
        { modelId: "kimi-k3", name: "" },
      ],
    },
  };
  const catalog = acpModelCatalog(setup, "glm");
  assert.deepEqual(
    catalog.models.map((model) => [model.id, model.name, model.efforts.map((effort) => effort.id)]),
    [
      ["glm-4.7", "glm-4.7", []],
      ["kimi-k3", "kimi-k3", ["low", "high"]],
    ],
  );
  assert.equal(catalog.models[0].isDefault, true);
  assert.equal(catalog.models[0].defaultEffort, undefined);
});

