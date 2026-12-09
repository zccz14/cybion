import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

import { readPackageSource } from "./package-source.ts"

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
const schema = readPackageSource("lib/thread-settings.ts")
const schemaFields = [...schema.matchAll(/^ {2}(\w+): /gm)].map(([, name]) => name)

test("the unified ThreadSettings schema names every concrete field once", () => {
  assert.deepEqual(schemaFields, [
    "model",
    "reasoning_effort",
    "service_tier_fast",
    "context_budget_tokens",
    "minimal_mode",
    "image_generation_model",
    "audio_transcription_model",
    "search_model",
    "max_loaded_manuals",
    "initial_manual_ids",
    "budget_usd_nanos",
  ])
  assert.doesNotMatch(schema, /\bThreadDefaults\b/)
  assert.doesNotMatch(schema, /threadSettingsFromDefaults|threadSettingsForNewThread|threadSettingsDefaults|threadSettingsOverrides/)
})

test("the schema carries one Thread converter and one PATCH writer", () => {
  assert.match(schema, /export function threadSettingsFromThread\(thread: Thread\): ThreadSettings/)
  assert.match(schema, /export function threadSettingsPatch\(next: ThreadSettings, base: ThreadSettings\): ThreadPatch \| null/)
})

test("the host keeps no defaults card or settings algorithm of its own", () => {
  assert.doesNotMatch(source, /\bThreadDefaultsCard\b/)
  assert.doesNotMatch(source, /\bThreadDefaults\b/)
  assert.doesNotMatch(source, /\/api\/thread-defaults/)
  for (const algorithm of ["sameThreadSettings", "threadSettingsFromThread", "threadSettingsPatch", "budgetTooLarge", "defaultsChanged"]) {
    assert.doesNotMatch(source, new RegExp(`\\b${algorithm}\\b`), `${algorithm} belongs inside the package`)
  }
})
