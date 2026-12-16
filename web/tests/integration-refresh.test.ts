import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { readPackageSource } from "./package-source.ts"
import test from "node:test"

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
const popover = readPackageSource("components/thread-settings-popover.tsx")
// The fields are shared with the account defaults form, so the pickers live here now.
const fields = readPackageSource("components/thread-settings-fields.tsx")
const modelSelect = readPackageSource("components/model-select.tsx")
const button = readPackageSource("components/thread-settings-button.tsx")

test("personal configuration takes one Norm key and never shows it back", () => {
  assert.match(source, /normKeyDescription: "Created on norm\.ntnl\.io under Downstream tokens\. Stored per user and never returned to the browser\./)
  assert.match(source, /normKeyDescription: "在 norm\.ntnl\.io 的「下游消费者」页创建。按用户保存，永远不会返回到浏览器。/)
  assert.match(source, /"\/api\/integrations\/norm"/)
  assert.match(source, /api_key: apiKey\.trim\(\)/)
  assert.match(source, /type="password" autoComplete="new-password"/)
  assert.match(source, /window\.confirm\(t\("normClearConfirm"\)\)/)
  assert.doesNotMatch(source, /openai_consumer_secret|api_base_url|api_key_configured/)
})

test("each upstream owns its model catalog and the model pickers group by upstream", () => {
  const view = readPackageSource("thread-view.tsx")
  const schema = readPackageSource("lib/thread-settings.ts")
  // The account's catalogs are read through the provider by the one settings
  // control, so no surface outside the package fetches or groups them any more.
  assert.match(readPackageSource("hooks/use-thread-settings-data.ts"), /`\/api\/integrations\/upstreams\/models\$\{kind \? `\?kind=\$\{kind\}` : ""\}`/)
  assert.match(fields, /modelGroups\(models\.data\?\.upstreams, value\.model\)/)
  assert.match(readPackageSource("lib/model-catalog.ts"), /export function modelSelection\(model: string\)/)
  assert.doesNotMatch(source, /catalogs=\{/)
  // The conversation's panel is the drop-in button: it fetches its own catalogs
  // through the provider, so the thread view passes none of them.
  assert.doesNotMatch(view, /catalogs=\{/)
  // The button takes the owner's whole Thread, which a reader of somebody else's Thread
  // does not have: only an owned row offers settings at all.
  assert.match(view, /\{ownedThread && <ThreadSettingsButton threadId=\{threadId\} value=\{ownedThread\}/)
  assert.match(button, /threadSettingsPatch\(next, saved\)/)
  assert.match(modelSelect, /<div key=\{index\} role="group"/)
  assert.match(modelSelect, /group\.name/)
  assert.doesNotMatch(source, /THREAD_MODELS/)
})
