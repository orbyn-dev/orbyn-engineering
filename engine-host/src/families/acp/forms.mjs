// Elicitation forms (T3 provider-acp/elicitationForm.ts, ported to plain JS).

import { isRecord } from "./process.mjs";

const formText = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

function choiceOptions(entries, toOption) {
  if (!Array.isArray(entries) || entries.length === 0) return undefined;
  const options = entries.map(toOption);
  return options.every((option) => option !== undefined) ? options : undefined;
}

function enumOptions(entries) {
  if (!Array.isArray(entries) || entries.length === 0 || !entries.every((value) => typeof value === "string")) return undefined;
  const counts = new Map();
  for (const value of entries) counts.set(value.trim(), (counts.get(value.trim()) ?? 0) + 1);
  const options = entries.map((value) => {
    const plain = value.trim();
    const label = plain !== "" && counts.get(plain) === 1 ? plain : JSON.stringify(value);
    return { label, description: label, value };
  });
  return new Set(options.map((option) => option.label)).size === options.length
    ? options
    : options.map((option) => {
        const label = JSON.stringify(option.value);
        return { ...option, label, description: label };
      });
}

function titledOption(entry) {
  if (!isRecord(entry)) return undefined;
  const label = formText(entry.title) ?? formText(entry.const);
  return typeof entry.const === "string" && label !== undefined ? { label, description: formText(entry.description) ?? label, value: entry.const } : undefined;
}

const optionValue = (option) => option.value ?? option.label;

function parseFormField(property) {
  if (!isRecord(property)) return undefined;
  switch (property.type) {
    case "string": {
      if ((property.enum ?? property.oneOf ?? undefined) === undefined) return { field: { kind: "text" }, options: [] };
      const options = Array.isArray(property.oneOf) ? choiceOptions(property.oneOf, titledOption) : enumOptions(property.enum);
      return options === undefined ? undefined : { field: { kind: "choice", values: new Set(options.map(optionValue)) }, options };
    }
    case "array": {
      const items = isRecord(property.items) ? property.items : undefined;
      const options =
        items?.type === "string"
          ? enumOptions(items.enum)
          : items !== undefined && items.type === undefined
            ? choiceOptions(items.anyOf, titledOption)
            : undefined;
      if (options === undefined) return undefined;
      const values = new Set(options.map(optionValue));
      const minItems = typeof property.minItems === "number" ? property.minItems : 0;
      const maxItems = typeof property.maxItems === "number" ? property.maxItems : Infinity;
      if (maxItems === 0 || minItems > maxItems || minItems > values.size) return undefined;
      return { field: { kind: "multiChoice", values, minItems, maxItems }, options };
    }
    case "boolean":
      return {
        field: { kind: "boolean" },
        options: [
          { label: "true", description: "Yes", value: "true" },
          { label: "false", description: "No", value: "false" },
        ],
      };
    case "number":
    case "integer":
      return { field: { kind: "number", integer: property.type === "integer" }, options: [] };
    default:
      return undefined;
  }
}

/** Types answers as the schema declares them; unknown keys and options are dropped. */
function typedAnswer(field, answer) {
  switch (field.kind) {
    case "text":
      return typeof answer === "string" ? answer : undefined;
    case "boolean":
      if (typeof answer === "boolean") return answer;
      return answer === "true" ? true : answer === "false" ? false : undefined;
    case "number": {
      const parsed = typeof answer === "number" ? answer : typeof answer === "string" && answer.trim().length > 0 ? Number(answer.trim()) : Number.NaN;
      if (!Number.isFinite(parsed)) return undefined;
      return field.integer && !Number.isInteger(parsed) ? undefined : parsed;
    }
    case "choice":
      return typeof answer === "string" && field.values.has(answer) ? answer : undefined;
    case "multiChoice": {
      const list = typeof answer === "string" ? answer.split(",").map((entry) => entry.trim()).filter(Boolean) : Array.isArray(answer) ? answer : undefined;
      if (list === undefined) return undefined;
      const selected = [...new Set(list.filter((entry) => typeof entry === "string" && field.values.has(entry)))];
      if (selected.length === 0 && list.length > 0) return undefined;
      return selected.length >= field.minItems && selected.length <= field.maxItems ? selected : undefined;
    }
    default:
      return undefined;
  }
}

/**
 * The generic ACP form parser. `questions` is the host protocol's question list keyed by the
 * field id, and `content` types the answers the core sends (keyed by the question text or the
 * field id) into the elicitation content, or undefined when a required field has no valid answer.
 */
export function parseElicitationForm(requestedSchema, message, { allowOther = false } = {}) {
  const schema = isRecord(requestedSchema) ? requestedSchema : undefined;
  const required = new Set(Array.isArray(schema?.required) ? schema.required.filter((key) => typeof key === "string") : []);
  const fields = new Map();
  const parsedFields = [];
  for (const [id, value] of Object.entries(isRecord(schema?.properties) ? schema.properties : {})) {
    const property = isRecord(value) ? value : undefined;
    const parsed = property === undefined ? undefined : parseFormField(property);
    if (property === undefined || parsed === undefined || formText(id) !== id) return undefined;
    fields.set(id, parsed.field);
    parsedFields.push({ id, property, options: parsed.options });
  }
  const companions = new Map();
  for (const [id, field] of fields) {
    const companionId = `${id}__other`;
    if (field.kind === "choice" && fields.get(companionId)?.kind === "text" && !required.has(id) && !required.has(companionId)) companions.set(id, companionId);
  }
  const folded = new Set(companions.values());
  const questions = [];
  for (const { id, property, options } of parsedFields) {
    if (folded.has(id)) continue;
    const kind = fields.get(id)?.kind;
    questions.push({
      id,
      header: formText(property.title) ?? `Question ${questions.length + 1}`,
      question: formText(property.description) ?? message,
      options,
      ...(kind === "text" || kind === "number" || companions.has(id) || (allowOther && kind === "choice") ? {} : { allowCustomAnswer: false }),
      ...(kind === "multiChoice" ? { multiSelect: true } : {}),
      ...(kind === "text" && !required.has(id) ? { required: false } : {}),
    });
  }
  return {
    questions,
    content: (answers) => {
      const entries = [];
      for (const [id, field] of fields) {
        if (folded.has(id)) continue;
        const answer = Object.hasOwn(answers, id) ? answers[id] : undefined;
        const typed = answer === undefined ? undefined : typedAnswer(field, answer);
        const companionId = companions.get(id);
        if (typed !== undefined) entries.push([id, typed]);
        else if (allowOther && field.kind === "choice" && typeof answer === "string" && answer.trim() !== "") entries.push([id, answer]);
        else if (companionId !== undefined && typeof answer === "string") entries.push([companionId, answer]);
        else if (required.has(id)) return undefined;
      }
      return Object.fromEntries(entries);
    },
  };
}

/** The core's answers (keyed by question text, then field id) typed for the form. */
export function formAnswers(form, decision) {
  const raw = isRecord(decision?.answers) ? decision.answers : {};
  const byId = {};
  for (const question of form.questions) {
    const answer = Object.hasOwn(raw, question.question) ? raw[question.question] : Object.hasOwn(raw, question.id) ? raw[question.id] : undefined;
    if (answer === undefined) continue;
    const options = Array.isArray(question.options) ? question.options : [];
    // The protocol's answers carry the labels people saw and join multi-selections with commas;
    // the schema is typed by the options' underlying values (T3's typedAnswer).
    const toValue = (token) => options.find((option) => option?.label === token)?.value ?? token;
    if (question.multiSelect) {
      byId[question.id] = typeof answer === "string" ? answer.split(",").map((entry) => entry.trim()).filter(Boolean).map(toValue) : Array.isArray(answer) ? answer.map((entry) => (typeof entry === "string" ? toValue(entry) : entry)) : answer;
    } else if (typeof answer === "string") {
      byId[question.id] = toValue(answer);
    } else {
      byId[question.id] = answer;
    }
  }
  return byId;
}
