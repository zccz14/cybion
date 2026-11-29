import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
const help = readFileSync(new URL("../src/lib/onboarding.ts", import.meta.url), "utf8")

const card = () => source.slice(source.indexOf("function NormUpstreamCard("), source.indexOf("function LinkitAutoEnsure("))

test("the settings page takes a Norm consumer key and stores it under one endpoint", () => {
  assert.match(source, /<NormUpstreamCard key=\{session\?\.sessionId\} sdk=\{sdk\} \/>/)
  assert.match(card(), /"\/api\/integrations\/norm"/)
  assert.match(card(), /method: "PUT"/)
  assert.match(card(), /api_key: apiKey\.trim\(\)/)
  // The copy is a flat dictionary: both sides must exist.
  assert.match(source, /normTitle: "Norm upstream"/)
  assert.match(source, /normTitle: "Norm 上游"/)
  assert.match(source, /normKeyDescription: "Created on norm\.ntnl\.io under Downstream tokens/)
  assert.match(source, /normKeyDescription: "在 norm\.ntnl\.io 的「下游消费者」页创建/)
  assert.match(source, /https:\/\/norm\.ntnl\.io\/#\/consumers/)
})

test("stopping is confirmed and sends an empty key", () => {
  assert.match(card(), /window\.confirm\(t\("normClearConfirm"\)\)/)
  assert.match(card(), /JSON\.stringify\(\{ api_key: "" \}\)/)
  assert.match(source, /normClearConfirm: "Stop using Norm\?/)
  assert.match(source, /normClearConfirm: "停止使用 Norm？/)
})

test("one endpoint is the whole settings surface for models", () => {
  // The account runs on exactly one endpoint: no second card, no endpoint
  // editor, and no silent connector that mints a credential on load.
  assert.doesNotMatch(source, /NormaiUpstreamCard|NormaiAutoConnect|UpstreamsManager|AddUpstreamForm/)
  assert.doesNotMatch(source, /"\/api\/integrations\/normai/)
  assert.doesNotMatch(source, /"\/api\/integrations\/upstreams"[^\n]*post|method: "POST", body: JSON\.stringify\(\{ name:/)
  assert.match(source, /normNotInUse: "No endpoint yet"/)
  assert.match(source, /normNotInUse: "尚未配置端点"/)
})

test("a workspace without an endpoint says where to paste a key", () => {
  assert.match(source, /endpoint\.data && !endpoint\.data\.configured && <Alert>/)
  assert.match(help, /noEndpointTitle: "No model endpoint yet"/)
  assert.match(help, /noEndpointTitle: "还没有模型端点"/)
})
