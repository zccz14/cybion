import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")

const card = () => source.slice(source.indexOf("function NormUpstreamCard("), source.indexOf("const NORMAI_HOST"))

test("the settings page takes a Norm consumer key and stores it under one endpoint", () => {
  assert.match(source, /<NormUpstreamCard key=\{session\?\.sessionId\} sdk=\{sdk\} \/>/)
  assert.match(card(), /"\/api\/integrations\/norm"/)
  assert.match(card(), /method: "PUT"/)
  assert.match(card(), /api_key: apiKey\.trim\(\)/)
  // The two文案 sidedefaults must both exist: the copy is a flat dictionary.
  assert.match(source, /normTitle: "Norm upstream"/)
  assert.match(source, /normTitle: "Norm 上游"/)
  assert.match(source, /normKeyDescription: "Created on norm\.ntnl\.io under Downstream tokens/)
  assert.match(source, /normKeyDescription: "在 norm\.ntnl\.io 的「下游消费者」页创建/)
  assert.match(source, /https:\/\/norm\.ntnl\.io\/#\/consumers/)
})

test("switching back is confirmed and sends an empty key", () => {
  assert.match(card(), /window\.confirm\(t\("normClearConfirm"\)\)/)
  assert.match(card(), /JSON\.stringify\(\{ api_key: "" \}\)/)
  assert.match(source, /normClearConfirm: "Switch back to NormAI\?/)
  assert.match(source, /normClearConfirm: "切回 NormAI？/)
})

test("the Norm row stays out of the fallback upstreams list", () => {
  // It is the switch, not a hand-editable endpoint: two editors would let the
  // card and the row disagree about which gateway the account runs on.
  assert.match(source, /function isNormUpstream/)
  assert.match(source, /hostname === NORM_HOST/)
  assert.match(source, /!isNormaiUpstream\(upstream\) && !isNormUpstream\(upstream\)/)
})

test("the NormAI card says its credential is idle while the account runs on Norm", () => {
  const normai = source.slice(source.indexOf("function NormaiUpstreamCard("), source.indexOf("function NormaiAutoConnect("))
  assert.match(normai, /const onNorm = norm\.data\?\.configured === true/)
  assert.match(normai, /\{onNorm && <Alert>/)
  assert.match(normai, /t\("normaiInactiveOnNorm"\)/)
  // And its buttons are disabled rather than minting a credential nothing uses.
  assert.match(normai, /disabled=\{onNorm \|\| reissue\.isPending\}/)
  assert.match(normai, /disabled=\{onNorm \|\| connect\.isPending\}/)
})
