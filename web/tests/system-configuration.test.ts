import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
const system = readFileSync(new URL("../src/components/system-configuration.tsx", import.meta.url), "utf8")
const personal = main.slice(main.indexOf("function ConfigurationPage("), main.indexOf("function ApiKeysPage("))

test("personal configuration contains only personal controls, even for administrators", () => {
  assert.match(personal, /function ConfigurationPage\(\{ sdk \}/)
  assert.doesNotMatch(personal, /isAdmin|ExperimentalFeatures|RequestHeaders|user_agent|originator|saveHeaders|SystemConfiguration/)
  for (const feature of ["NormUpstreamCard", "LinkitNotifications", "/api/integrations/norm", 'to="/api"', 'to="/workers"']) assert.ok(personal.includes(feature))
  assert.doesNotMatch(personal, /ThreadDefaultsCard/)
  assert.doesNotMatch(personal, /CtxIntegration|integrations\/ctx/)
  assert.match(main, /path="\/configuration" element=\{<ConfigurationPage sdk=\{sdk\} \/>/)
  assert.match(main, /path="\/settings" element=\{<ConfigurationPage sdk=\{sdk\} \/>/)
})

test("the personal page offers exactly one endpoint card and no endpoint editor", () => {
  assert.match(personal, /<NormUpstreamCard key=\{session\?\.sessionId\} sdk=\{sdk\} \/>/)
  assert.doesNotMatch(personal, /NormaiUpstreamCard|UpstreamsCard|UpstreamsManager|AddUpstreamForm/)
})

test("system configuration has a dedicated route, bilingual title, and admin navigation entry", () => {
  assert.match(main, /path="\/admin\/configuration" element=\{<SystemConfigurationPage sdk=\{sdk\} \/>/)
  assert.match(main, /pathname\.startsWith\("\/admin\/configuration"\)\) return t\("systemConfiguration"\)/)
  assert.match(main, /const administrationNav = isAdmin\s+\? \[[\s\S]*?to: "\/admin\/configuration"[\s\S]*?\]\s+: \[\]/)
  assert.match(main, /systemConfiguration: "系统配置"/)
  assert.match(main, /systemConfiguration: "System configuration"/)
  assert.match(main, /configuration: "个人配置"/)
  assert.match(main, /configuration: "Personal settings"/)
  assert.match(main, /<SystemConfiguration key=\{sessionId\}/)
})

test("Work holds the Thread list, its presets and the devices, and there is no empty System group", () => {
  const work = main.match(/const workNav = \[([\s\S]*?)\n  \]/)![1]
  // Sharing is a category of the Thread list, not a destination of its own, and a preset
  // configures how a Thread is built, so it belongs beside the list rather than under
  // configuration.
  assert.deepEqual([...work.matchAll(/to: "([^\"]+)"/g)].map((match) => match[1]), ["/threads", "/voice", "/presets", "/workers", "/machines"])
  const configuration = main.match(/const configurationNav = \[([\s\S]*?)\n  \]/)![1]
  assert.doesNotMatch(configuration, /\/presets/)
  assert.doesNotMatch(main, /navSystem|systemNav/)
  assert.match(main, /id: "work", label: t\("navWork"\), items: workNav/)
  assert.match(main, /to: "\/system", label: t\("systemResources"\)/)
})

test("system editors mount only after verified administrator access and scope caches to the session", () => {
  const boundary = system.slice(system.indexOf("export function SystemConfiguration("), system.indexOf("function ExperimentalFeaturesCard("))
  const mount = boundary.indexOf("<ExperimentalFeaturesCard")
  for (const gate of ["access.isPending", "access.error", "access.data?.is_admin !== true"]) assert.ok(boundary.indexOf(gate) < mount)
  assert.match(main, /queryKey: \["me", sdk\.session\.getState\(\)\.sessionId\]/)
  assert.match(system, /queryKey: \["me", sessionId\]/)
  assert.match(system, /\["system-configuration", sessionId, "experimental-features"\]/)
  assert.doesNotMatch(system, /useEffect|queryKey: \["integrations"\]/)
  for (const key of ["thread_id_header", "session_id_header"]) assert.ok(system.includes(key))
  assert.doesNotMatch(system, /user_agent|originator|RequestHeaders/)
})

test("governed manuals groups notes, the manual and the archive by lifetime", () => {
  const work = main.match(/const workNav = \[([\s\S]*?)\n  \]/)![1]
  const manuals = main.match(/const manualNav = \[([\s\S]*?)\n  \]/)![1]
  const audit = main.match(/const auditNav = \[([\s\S]*?)\n  \]/)![1]
  assert.deepEqual([...manuals.matchAll(/to: "([^"]+)"/g)].map((match) => match[1]), ["/notes", "/manuals", "/archive"])
  assert.doesNotMatch(work, /"\/manuals"/)
  assert.doesNotMatch(audit, /"\/history"/)
  assert.match(main, /id: "manuals", label: t\("navContexts"\), items: manualNav/)
  assert.match(main, /navContexts: "上下文"/)
  assert.match(main, /navContexts: "Context"/)
  assert.match(main, /notes: "便签"/)
  assert.match(main, /notes: "Notes"/)
  assert.match(main, /path="\/notes" element=\{<NotesPage sdk=\{sdk\} \/>/)
  assert.match(main, /pathname\.startsWith\("\/notes"\)\) return t\("notesTitle"\)/)
})

test("the thread delete dialog lists the open notes it tears off", () => {
  assert.match(main, /const openThreadNotes = \(threadNotes\.data\?\.open \?\? \[\]\)\.filter\(\(note\) => note\.thread_id === threadId\)/)
  assert.match(main, /\{openThreadNotes\.map\(\(note\) => <li key=\{note\.id\}/)
  assert.match(main, /deleteThreadNotes: "本线程未划掉的便签会一并撕掉："/)
})
