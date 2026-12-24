import { ensureSyntaxTree, syntaxHighlighting } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { highlightTree } from "@lezer/highlight";
import { describe, expect, it } from "vitest";
import { editorHighlightStyle } from "./editorTheme";
import { languageLabelForPath, loadSyntaxExtension } from "./extraGrammars";

async function collectHighlightClasses(path: string, doc: string): Promise<Array<{ text: string; classes: string }>> {
  const ext = await loadSyntaxExtension(path);
  const state = EditorState.create({
    doc,
    extensions: [ext, syntaxHighlighting(editorHighlightStyle)],
  });
  const tree = ensureSyntaxTree(state, doc.length, 2000);
  expect(tree, `Expected syntax tree for ${path}`).not.toBeNull();
  const tokens: Array<{ text: string; classes: string }> = [];
  highlightTree(tree!, editorHighlightStyle, (from, to, classes) => {
    tokens.push({ text: doc.slice(from, to), classes });
  });
  return tokens;
}

describe("extra IDE language grammars", () => {
  it("highlights YAML keys, comments, booleans, null, numbers, and strings using Orbyn syntax tags", async () => {
    const doc = [
      "---",
      "# App configuration",
      'name: "orbyn"',
      "enabled: true",
      "retries: 42",
      "optional: null",
    ].join("\n");
    const tokens = await collectHighlightClasses("config.yaml", doc);
    expect(tokens.some((t) => t.text === "# App configuration")).toBe(true);
    expect(tokens.some((t) => t.text === "name")).toBe(true);
    expect(tokens.some((t) => t.text === '"orbyn"')).toBe(true);
    expect(tokens.some((t) => t.text === "true")).toBe(true);
    expect(tokens.some((t) => t.text === "42")).toBe(true);
    expect(tokens.some((t) => t.text === "null")).toBe(true);
    expect(languageLabelForPath("deploy.yml")).toBe("YAML");
  });

  it("highlights TOML tables, comments, keys, strings, booleans, and numbers", async () => {
    const doc = [
      "# Cargo config",
      "[package]",
      'name = "orbyn"',
      "edition = 2024",
      "publish = false",
    ].join("\n");
    const tokens = await collectHighlightClasses("Cargo.toml", doc);
    expect(tokens.some((t) => t.text === "# Cargo config")).toBe(true);
    expect(tokens.some((t) => t.text === "[package]")).toBe(true);
    expect(tokens.some((t) => t.text === "name")).toBe(true);
    expect(tokens.some((t) => t.text === '"orbyn"')).toBe(true);
    expect(tokens.some((t) => t.text === "2024")).toBe(true);
    expect(tokens.some((t) => t.text === "false")).toBe(true);
    expect(languageLabelForPath("Cargo.toml")).toBe("TOML");
  });

  it("highlights Go keywords, types, functions, strings, numbers, and comments", async () => {
    const doc = [
      "package main",
      "// greet prints a message",
      'func greet(n int) string {',
      '  return "hello"',
      "}",
    ].join("\n");
    const tokens = await collectHighlightClasses("main.go", doc);
    expect(tokens.some((t) => t.text === "package")).toBe(true);
    expect(tokens.some((t) => t.text === "func")).toBe(true);
    expect(tokens.some((t) => t.text === "greet")).toBe(true);
    expect(tokens.some((t) => t.text === "int")).toBe(true);
    expect(tokens.some((t) => t.text === '"hello"')).toBe(true);
    expect(tokens.some((t) => t.text === "// greet prints a message")).toBe(true);
    expect(languageLabelForPath("main.go")).toBe("Go");
  });

  it("highlights Shell/Bash/Zsh shebang, keywords, variables, strings, and comments", async () => {
    const doc = [
      "#!/usr/bin/env bash",
      "# build script",
      'if [ -n "$HOME" ]; then',
      '  echo "ok" 123',
      "fi",
    ].join("\n");
    for (const file of ["run.sh", "run.bash", "run.zsh"]) {
      const tokens = await collectHighlightClasses(file, doc);
      expect(tokens.some((t) => t.text === "#!/usr/bin/env bash")).toBe(true);
      expect(tokens.some((t) => t.text === "# build script")).toBe(true);
      expect(tokens.some((t) => t.text === "if")).toBe(true);
      expect(tokens.some((t) => t.text === "echo")).toBe(true);
      expect(tokens.some((t) => t.text === "123")).toBe(true);
    }
    expect(languageLabelForPath("run.sh")).toBe("Shell");
    expect(languageLabelForPath("run.zsh")).toBe("Zsh");
  });

  it("highlights SQL keywords, types, functions, strings, numbers, and comments", async () => {
    const doc = [
      "-- fetch active users",
      "SELECT COUNT(id) FROM users WHERE active = true AND limit_val > 10 AND name = 'Ada';",
    ].join("\n");
    const tokens = await collectHighlightClasses("query.sql", doc);
    expect(tokens.some((t) => t.text === "-- fetch active users")).toBe(true);
    expect(tokens.some((t) => t.text === "SELECT")).toBe(true);
    expect(tokens.some((t) => t.text === "COUNT")).toBe(true);
    expect(tokens.some((t) => t.text === "true")).toBe(true);
    expect(tokens.some((t) => t.text === "10")).toBe(true);
    expect(tokens.some((t) => t.text === "'Ada'")).toBe(true);
    expect(languageLabelForPath("schema.sql")).toBe("SQL");
  });

  it("highlights C and C++ preprocessor directives, keywords, types, strings, and comments", async () => {
    const doc = [
      "#include <iostream>",
      "// entry point",
      "int main() {",
      '  const char* msg = "hi";',
      "  return 0;",
      "}",
    ].join("\n");
    for (const file of ["a.c", "a.h", "a.cpp", "a.hpp", "a.cc", "a.cxx"]) {
      const tokens = await collectHighlightClasses(file, doc);
      expect(tokens.some((t) => t.text === "#include")).toBe(true);
      expect(tokens.some((t) => t.text === "// entry point")).toBe(true);
      expect(tokens.some((t) => t.text === "int")).toBe(true);
      expect(tokens.some((t) => t.text === "main")).toBe(true);
      expect(tokens.some((t) => t.text === "const")).toBe(true);
      expect(tokens.some((t) => t.text === '"hi"')).toBe(true);
      expect(tokens.some((t) => t.text === "0")).toBe(true);
    }
    expect(languageLabelForPath("main.c")).toBe("C");
    expect(languageLabelForPath("main.cpp")).toBe("C++");
  });

  it("highlights XML, SVG, and Plist tags, attributes, strings, and comments via @codemirror/lang-html", async () => {
    const doc = [
      "<!-- vector icon -->",
      '<svg viewBox="0 0 24 24"><path d="M0 0h24v24H0z" /></svg>',
    ].join("\n");
    for (const file of ["data.xml", "icon.svg", "Info.plist"]) {
      const tokens = await collectHighlightClasses(file, doc);
      expect(tokens.some((t) => t.text.includes("vector icon"))).toBe(true);
      expect(tokens.some((t) => t.text === "svg")).toBe(true);
      expect(tokens.some((t) => t.text === "viewBox")).toBe(true);
      expect(tokens.some((t) => t.text === '"0 0 24 24"')).toBe(true);
    }
    expect(languageLabelForPath("icon.svg")).toBe("SVG");
    expect(languageLabelForPath("Info.plist")).toBe("XML");
  });
});
