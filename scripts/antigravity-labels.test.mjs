import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import ts from "typescript";

const source = await readFile(new URL("../src/i18n.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext } }).outputText;
const { displayMetricLabel, setActiveLocale } = await import(`data:text/javascript;base64,${Buffer.from(compiled).toString("base64")}`);

const ROWS = ["Session", "Weekly", "Claude", "Claude Weekly"];
const names = (locale, providerId) => {
  setActiveLocale(locale);
  return ROWS.map((label) => displayMetricLabel(label, providerId));
};

test("Antigravity rows are named like Antigravity's own Usage panel", () => {
  assert.deepEqual(names("zh", "antigravity"), ["Gemini 5 小时", "Gemini 每周", "Claude/GPT 5 小时", "Claude/GPT 每周"]);
  assert.deepEqual(names("en", "antigravity"), ["Gemini 5h", "Gemini weekly", "Claude & GPT 5h", "Claude & GPT weekly"]);
  assert.deepEqual(names("ru", "antigravity"), ["Gemini 5 ч", "Gemini за неделю", "Claude и GPT 5 ч", "Claude и GPT за неделю"]);
  // An account-suffixed card id is still the Antigravity family.
  assert.deepEqual(names("zh", "antigravity@acct"), names("zh", "antigravity"));
});

test("other cards and unnamed rows keep the shared labels", () => {
  assert.deepEqual(names("zh", "claude"), ["会话", "每周", "Claude", "Claude Weekly"]);
  assert.deepEqual(names("zh", undefined), ["会话", "每周", "Claude", "Claude Weekly"]);
  assert.deepEqual(names("en", "codex"), ROWS);
  setActiveLocale("zh");
  assert.equal(displayMetricLabel("Argon Weekly", "antigravity"), "Argon Weekly");
  assert.equal(displayMetricLabel("Today", "antigravity"), displayMetricLabel("Today"));
  assert.equal(displayMetricLabel("Fable weekly", "claude"), "Fable 每周");
});
