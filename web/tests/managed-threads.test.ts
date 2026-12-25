import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { readPackageSource } from "./package-source.ts"
import test from "node:test"

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")

test("hosted UI requests one Auth Mini token for every downstream service", () => {
  assert.match(source, /authMiniBaseUrl="https:\/\/auth\.ntnl\.io"/)
  assert.match(source, /new Set\(\["cybion\.ntnl\.io", "linkit\.ntnl\.io", "openai\.ntnl\.io", "ctx\.ntnl\.io", "normai\.ntnl\.io", window\.location\.hostname\]\)/)
  assert.match(source, /audiences=\{AUTH_AUDIENCES\}/)
  assert.doesNotMatch(source, /audience="cybion\.ntnl\.io"/)
  assert.match(source, /autoRedirectToLogin/)
})

test("threads are the only conversation hierarchy", () => {
  assert.match(source, /HashRouter/)
  assert.match(source, /path="\/threads"/)
  assert.match(source, /path="\/threads\/:threadId"/)
  assert.match(source, /\/api\/threads/)
  assert.doesNotMatch(source, /subthread/i)
  assert.doesNotMatch(source, /main_thread/i)
  assert.doesNotMatch(source, /GoalState/)
})

test("new thread preparation waits for the first message before creating a thread", () => {
  assert.match(source, /path="\/threads" element=\{<ThreadsHomePage/)
  assert.match(source, /path="\/threads\/new" element=\{<NewThreadPage/)
  assert.match(source, /function NewThreadPage\(/)
  assert.match(source, /\/api\/threads\/start/)
  assert.match(source, /newThreadPrompt/)
})

test("manuals are managed through a progressive disclosure tree", () => {
  assert.match(source, /path="\/manuals" element=\{<ManualsPage/)
  assert.match(source, /\/api\/manuals/)
  assert.match(source, /<ul role="tree"/)
  assert.match(source, /parent_id/)
  assert.match(source, /manualContent/)
  const nodes = source.slice(source.indexOf("function CommonBranch("), source.indexOf("function ManualPane("))
  assert.match(nodes, /onSelect\(node\.id\)/)
  assert.match(source, /<span className="flex min-w-0 flex-1 flex-col gap-0\.5">/)
  assert.doesNotMatch(source, /min-w-0 truncate font-medium/)
  assert.match(source, /useState<ReadonlySet<string>>\(new Set\(\)\)/)
  assert.doesNotMatch(source, /ctxSectionExpansionId/)
  assert.match(source, /const nested = children\.get\(manual\.id\) \?\? \[\]/)
  assert.match(source, /const isExpanded = expanded\.has\(manual\.id\)/)
  // the selected manual id lives in the URL: refresh restores the pane, and
  // the tree expands the ancestor chain and scrolls the row into view
  assert.match(source, /searchParams\.get\("manual"\)/)
  assert.match(source, /manualAncestorIds\(manuals, selectedId\)/)
  assert.match(source, /commonForestAncestorIds\(commonRoots, selectedId\)/)
  assert.match(source, /scrollIntoView\(\{ block: "nearest" \}\)/)
  // the editor keeps parenting on the tree and moves deletion up next to the
  // heading; the old parent selector and the use-in-conversation block are gone
  const form = source.slice(source.indexOf("function ManualEditorForm("), source.indexOf("function InsightsPage("))
  assert.doesNotMatch(form, /manualParent|manual-parent/)
  assert.doesNotMatch(form, /useReference|manualReferencePrompt/)
  assert.match(form, /deleteSelected/)
  // the name is the heading itself with rename and delete icons after it, and
  // the fields carry their own click-to-open help modals; the old hint is gone
  assert.doesNotMatch(source, /manualEditorHint/)
  assert.match(form, /aria-label=\{t\("rename"\)\}/)
  assert.match(form, /aria-label=\{t\("deleteManual"\)\}/)
  assert.match(source, /function ManualFieldHelp\(\{ label, help \}/)
  assert.match(form, /<ManualFieldHelp label=\{t\("manualDescription"\)\} help=\{t\("manualUseWhenHelp"\)\} \/>/)
  assert.match(form, /<ManualFieldHelp label=\{t\("manualContent"\)\} help=\{t\("manualBodyHelp"\)\} \/>/)
  assert.match(source, /<DialogTrigger asChild>/)
  assert.match(source, /<DialogDescription className="text-pretty">/)
  assert.match(form, /renaming/)
  // the local branch drags with the CTX interaction: dnd-kit sensors, three
  // drop zones, and a fractional-key move through /api/manuals/{id}/move
  assert.match(source, /from "@dnd-kit\/core"/)
  assert.match(source, /<DndContext/)
  assert.match(source, /MouseSensor, \{ activationConstraint: \{ distance: 4 \} \}/)
  assert.match(source, /TouchSensor, \{ activationConstraint: \{ delay: 220, tolerance: 6 \} \}/)
  assert.match(source, /useDraggable/)
  assert.match(source, /useDroppable/)
  assert.match(source, /manualTreeIndex\(manuals\)/)
  assert.match(source, /manualPlacementFor\(index, moving, over, target\.zone\)/)
  assert.match(source, /manualCurrentPlacement\(index, moving\)/)
  assert.match(source, /\/api\/manuals\/\$\{encodeURIComponent\(input\.id\)\}\/move/)
  assert.match(source, /sort_key: string/)
})

test("the Manuals page is an edge-to-edge tree beside a full-width reading pane", () => {
  const manuals = source.slice(source.indexOf("function ManualsPage("), source.indexOf("function ManualEditorForm("))
  assert.match(manuals, /<main className="flex min-h-\[calc\(100svh-3\.5rem\)\] flex-col lg:flex-row">/)
  assert.match(manuals, /<aside className="border-b bg-sidebar\/40 p-3 lg:w-80 lg:shrink-0 lg:border-b-0 lg:border-r">/)
  assert.match(manuals, /<section className="flex w-full min-w-0 flex-col lg:min-h-0 lg:flex-1">/)
  assert.match(manuals, /content=\{commonSelected\.content\}/)
  assert.doesNotMatch(manuals, /<Page |CtxIntegrationCard/)
})

test("every thread renders through the shared chat primitives", () => {
  // The conversation surface — scroller, transcript, record renderer — is the package's.
  const view = readPackageSource("thread-view.tsx")
  const message = readPackageSource("components/history-message.tsx")
  assert.match(view, /<MessageScrollerProvider autoScroll defaultScrollPosition="end">/)
  assert.match(view, /<MessageScrollerViewport>/)
  assert.match(view, /<MessageScrollerContent/)
  assert.match(view, /<MessageScrollerButton behavior="auto"/)
  assert.match(message, /<Message align="end">/)
  assert.match(message, /record\.kind === "input"/)
  for (const text of [view, message]) {
    assert.doesNotMatch(text, /record\.(request_input_id|role|content|visible)/)
    assert.doesNotMatch(text, /<MessageAvatar/)
    assert.doesNotMatch(text, /<MessageHeader/)
  }
})

test("history renders reasoning summaries", () => {
  assert.match(source, /recordReasoning: "推理 \(Reasoning\)"/)
  assert.match(source, /function isReasoningRecord\(record: HistoryRecord\)/)
  assert.match(source, /function reasoningSummary\(record: HistoryRecord\)/)
})

test("thread settings are one form control the three surfaces render", () => {
  const popover = readPackageSource("components/thread-settings-popover.tsx")
  // One control, one schema: the fields are a plain value/onChange form, so the
  // account defaults, the new-Thread composer and a Thread's panel cannot drift.
  const fields = readPackageSource("components/thread-settings-fields.tsx")
  const button = readPackageSource("components/thread-settings-button.tsx")
  const schema = readPackageSource("lib/thread-settings.ts")
  const view = readPackageSource("thread-view.tsx")
  // 三个界面都是同一个控件，而每个界面的数据流由包里的钩子拥有：宿主只把关卡
  // 的值递进去，不比较、不拼负载。
  assert.match(source, /<ThreadSettingsPopover value=\{value\} onChange=\{edit\}/)
  // 所有线程预设（含内置 default）全部在「线程预设」页编辑，个人配置页不再留过渡卡片。
  assert.doesNotMatch(source, /ThreadDefaultsCard|threadDefaultsOpenPresets/)
  assert.match(source, /const settings = useNewThreadSettings\(/)
  // 宿主不再自己转值、比较或拼负载——这些算法签名也不在公开面上。
  assert.doesNotMatch(source, /threadSettings(FromThread|FromDefaults|ForNewThread|Defaults|Patch|Overrides)\(/)
  assert.doesNotMatch(source, /sameThreadSettings\(/)
  assert.equal(view.match(/<ThreadSettingsButton /g)?.length, 1)
  assert.doesNotMatch(view, /<ThreadSettingsPopover /)
  // The control takes a value and gives back the next one; it neither reads a
  // Thread nor writes one, which is what keeps it usable on all three surfaces.
  assert.match(fields, /<K extends keyof ThreadSettings>\(field: K, next: ThreadSettings\[K\]\) => onChange\(\{ \.\.\.value, \[field\]: next \}\)/)
  assert.doesNotMatch(fields, /useThread\(|mutate\(|fetch\(/)
  // The scale is the schema's own union, so the panel cannot offer an effort the
  // API refuses; every surface reads this one list.
  assert.match(schema, /REASONING_EFFORTS = \["none", "low", "medium", "high", "xhigh", "max"\]/)
  assert.match(fields, /ZapIcon/)
  assert.match(fields, /<Switch aria-label=\{copyFor\(language, "fastMode"\)\}/)
  // The popover is only the shell over that control.
  assert.match(popover, /<ThreadSettingsFields idPrefix="thread-settings" value=\{value\} onChange=\{onChange\}/)
  assert.doesNotMatch(popover, /REASONING_EFFORTS\.map/)
  assert.doesNotMatch(source, /id="new-thread-web-search"/)
  assert.doesNotMatch(source, /id="default-thread-web-search"/)
  assert.doesNotMatch(source, /settings\.mutate\(\{ web_search/)
  assert.doesNotMatch(source, /\.web_search\b/)
  assert.doesNotMatch(source, /\.image_generation\b/)
  // Web search stays always-on; image generation follows the model chosen at the
  // Thread and account levels, read from the upstream image catalogs.
  assert.match(source, /"\/api\/integrations\/upstreams\/models"/)
  assert.match(fields, /imageModelOptions\(imageModels\.data\?\.upstreams,/)
  assert.match(popover, /imageModelOptions/)
  // Every setting the schema names reaches the control from one value: no call
  // site copies a field by hand, so none of them can leave one out.
  for (const name of ["context_budget_tokens", "max_loaded_manuals", "initial_manual_ids", "minimal_mode", "image_generation_model", "audio_transcription_model", "search_model", "budget_usd_nanos"]) {
    assert.match(schema, new RegExp(`\\b${name}\\b`), `the schema carries ${name}`)
    assert.match(fields, new RegExp(`value\\.${name}|fallback\\.${name}|"${name}"`), `the control renders ${name}`)
    assert.doesNotMatch(source, new RegExp(`${name}=\\{`), `the host may not pass ${name} by hand`)
  }
  // The Thread's own surface PATCHes only what changed, computed by the schema.
  assert.match(button, /threadSettingsPatch\(next, saved\)/)
  assert.match(button, /settings\.mutate\(patch\)/)
  assert.doesNotMatch(button, /usdBudget=\{\{/)
})

test("the tools page groups the shared tool catalog by responsible party", () => {
  const catalog = JSON.parse(readFileSync(new URL("../../tools.json", import.meta.url), "utf8"))
  assert.match(source, /import toolCatalog from "\.\.\/\.\.\/tools\.json"/)
  // `manual`, `note` and `native` share one Controller group; `worker` is the device.
  assert.match(source, /\[\.\.\.toolCatalog\.kernel\.map\(\(tool\) => tool\.name\), \.\.\.toolCatalog\.note\.map\(\(tool\) => tool\.name\), \.\.\.toolCatalog\.thread\.map\(\(tool\) => tool\.name\), \.\.\.toolCatalog\.workspace\.map\(\(tool\) => tool\.name\), \.\.\.Object\.keys\(toolCatalog\.native\)\]/)
  assert.match(source, /toolCatalog\.worker\.map/)
  assert.match(source, /title: t\("phaseKernel"\)/)
  assert.match(source, /title: t\("phaseDevice"\)/)
  assert.match(source, /toolsKernelHint/)
  assert.match(source, /toolsDeviceHint/)
  assert.doesNotMatch(source, /toolCybion|toolOpenAi/)
  const names = [
    ...catalog.kernel.map((tool: { name: string }) => tool.name),
    ...catalog.note.map((tool: { name: string }) => tool.name),
    ...catalog.thread.map((tool: { name: string }) => tool.name),
    ...catalog.workspace.map((tool: { name: string }) => tool.name),
    ...catalog.worker.map((tool: { name: string }) => tool.name),
    ...Object.keys(catalog.native),
  ]
  for (const name of names) {
    const label = source.match(new RegExp(`${name}: "(tool[A-Za-z]+)"`))
    assert.ok(label, `missing tool label for ${name}`)
    const occurrences = source.match(new RegExp(`${label[1]}:`, "g")) ?? []
    assert.ok(occurrences.length >= 2, `${label[1]} needs English and Chinese copy`)
  }
  const mapped = [...source.matchAll(/\n  (\w+): "tool[A-Za-z]+",/g)].map((match) => match[1])
  for (const name of mapped) {
    assert.ok(names.includes(name), `stale tool label for ${name}`)
  }
})

test("the management surfaces expose integration keys, eXe onboarding and legacy Worker management", () => {
  assert.match(source, /\/api\/api-keys/)
  assert.match(source, /\/api\/workers/)
  const connections = readFileSync(new URL("../src/components/worker-connections.tsx", import.meta.url), "utf8")
  assert.match(connections, /ExeDevices/)
  assert.match(connections, /\/api\/worker-pairings\//)
  const exeDevices = readFileSync(new URL("../src/components/exe-devices.tsx", import.meta.url), "utf8")
  assert.match(exeDevices, /\/api\/exe-release/)
  assert.match(exeDevices, /\/api\/exe\/devices/)
  assert.doesNotMatch(source, /tenant_id|\/turn|run_id|turn_index/)
})

test("the Worker page uses the controller release manifest and guided connections", () => {
  assert.match(source, /WorkerConnections/)
  assert.doesNotMatch(source, /CYBION_WORKER_RELEASE/)
})

test("the hosted shell keeps the outer navigation and Linkit account surface", () => {
  for (const group of ["navWork", "navAudit", "navAdministration", "navConfiguration"]) {
    assert.match(source, new RegExp(`${group}:`))
  }
  for (const route of ["/reasoning-audit", "/archive", "/system", "/configuration"]) {
    assert.match(source, new RegExp(`to: \"${route}\"`))
  }
  assert.match(source, /<LinkitProvider/)
  assert.match(source, /import \{ AppLayout, Markdown, type AppNavGroup \} from "@zccz14\/ux"/)
  assert.doesNotMatch(source, /<LinkitMyInfo/)
})

test("the shadcn tooltip manual and layered error boundaries protect the shell", () => {
  // the shared provider still wraps the shell, but the editor reads no
  // per-field tooltip parts any more: the field help is a modal
  assert.match(source, /import \{ TooltipProvider \} from "@\/components\/ui\/tooltip"/)
  assert.doesNotMatch(source, /TooltipTrigger/)
  assert.match(source, /<TooltipProvider delayDuration=\{0\}>/)
  assert.match(source, /import \{ ErrorBoundary, ErrorBoundaryFallback \} from "@\/components\/error-boundary"/)
  assert.match(source, /resetKeys=\{\[location\.pathname\]\}/)
  assert.match(source, /<ErrorBoundary fallback=/)
})

test("narrow screens render a dedicated searchable thread list instead of the sidebar switcher", () => {
  const list = readFileSync(new URL("../src/components/thread-list.tsx", import.meta.url), "utf8")
  const hooks = readFileSync(new URL("../src/hooks/use-mobile.ts", import.meta.url), "utf8")
  assert.match(source, /function ThreadsHomePage\(/)
  assert.match(source, /function ThreadListPage\(/)
  assert.match(source, /import \{ ThreadListPane, useUnreadThreadCount \} from "@\/components\/thread-list"/)
  assert.equal(source.match(/\{desktop && <aside/g)?.length, 2)
  // The narrow page and both sidebars render the one self-fetching pane, so the list cannot
  // be re-implemented per surface in the shell.
  assert.equal(source.match(/<ThreadListPane /g)?.length, 3)
  assert.match(source, /aria-label=\{t\("backToThreads"\)\}/)
  assert.match(hooks, /export function useIsDesktopLayout\(/)
  assert.match(list, /ThreadListControls/)
  assert.match(list, /onCreate/)
})

test("archived and shared Threads are categories of the one list, not lists of their own", () => {
  const list = readFileSync(new URL("../src/components/thread-list.tsx", import.meta.url), "utf8")
  const search = readFileSync(new URL("../src/lib/thread-search.ts", import.meta.url), "utf8")
  const controls = readFileSync(new URL("../src/components/thread-list-controls.tsx", import.meta.url), "utf8")
  // One control bar, one preset per view: archived and shared are chips like the rest,
  // so they inherit the URL, the search box and the shared paging.
  assert.match(search, /THREAD_LIST_VIEWS = \["all", "mine", "api", "unread", "running", "failed", "blocked", "archived", "shared"\]/)
  assert.match(search, /archived: \[\["archived", "true"\]\]/)
  assert.match(search, /export function sharedThreadsUrl\(hidden: boolean, cursor\?: string \| null\)/)
  assert.match(controls, /archived: "已归档"/)
  assert.match(controls, /shared: "分享给我"/)
  assert.match(controls, /emptyArchived: "还没有归档的对话"/)
  assert.match(controls, /emptyShared: "还没有人把 Thread 分享给你。"/)
  // The one row shape serves every category; the only difference is the action it carries.
  assert.match(list, /function ThreadRow\(\{ row, language \}/)
  assert.match(list, /action: filters\.view === "archived"\s*\? restoreAction\(thread\)/)
  assert.match(list, /action: shareAction\(item\)/)
  assert.match(list, /archived: false/)
  assert.match(list, /restore: "恢复"/)
  assert.doesNotMatch(list, /ArchivedThreadGroup/)
  assert.match(readPackageSource("thread-view.tsx"), /archived_at \?\? null\) !== null/)
})

test("integration-created threads keep their origin chip and external reference", () => {
  const status = readFileSync(new URL("../src/components/thread-status.tsx", import.meta.url), "utf8")
  const view = readPackageSource("thread-view.tsx")
  const copy = readPackageSource("copy.ts")
  assert.match(source, /created_by: "web" \| "api"/)
  assert.match(copy, /apiOriginHint/)
  assert.match(view, /created_by === "api"/)
  assert.match(status, /created_by === "api"/)
  assert.match(status, /external_ref/)
})

test("thread lists share one server-side filter control bar", () => {
  const list = readFileSync(new URL("../src/components/thread-list.tsx", import.meta.url), "utf8")
  const controls = readFileSync(new URL("../src/components/thread-list-controls.tsx", import.meta.url), "utf8")
  const search = readFileSync(new URL("../src/lib/thread-search.ts", import.meta.url), "utf8")
  assert.match(list, /import \{ ThreadListControls, ThreadListEmptyState, ThreadListMore, type ThreadListPagination \} from "@\/components\/thread-list-controls"/)
  assert.match(source, /const \[searchParams, setSearchParams\] = useSearchParams\(\)/)
  assert.match(source, /const threadListFilters = useMemo\(\(\) => parseThreadListFilters\(searchParams\), \[searchParams\]\)/)
  assert.match(source, /setSearchParams\(serializeThreadListFilters\(filters\)\)/)
  assert.doesNotMatch(source, /useState<ThreadListFilters>/)
  assert.match(list, /placeholderData: keepPreviousData/)
  assert.match(list, /threadListUrl\(filters\)/)
  assert.match(list, /ThreadListControls/)
  assert.match(controls, /aria-pressed=\{filters\.view === view\}/)
  assert.match(controls, /setTimeout\(\(\) => onFiltersChange/)
  assert.doesNotMatch(search, /matchesThreadQuery/)
  assert.match(search, /viewParams/)
  assert.match(search, /origin/)
  assert.match(search, /status/)
})

test("thread lists paginate with keyset cursors and scroll loading", () => {
  const list = readFileSync(new URL("../src/components/thread-list.tsx", import.meta.url), "utf8")
  const controls = readFileSync(new URL("../src/components/thread-list-controls.tsx", import.meta.url), "utf8")
  const search = readFileSync(new URL("../src/lib/thread-search.ts", import.meta.url), "utf8")
  assert.match(list, /useInfiniteQuery/)
  assert.match(list, /getNextPageParam: \(lastPage\) => lastPage\.next_cursor/)
  assert.match(list, /mergeThreadPages\(owned\.data\?\.pages/)
  // The list pages and polls its own rows: no page above it runs a thread query.
  assert.doesNotMatch(source, /useInfiniteQuery/)
  assert.doesNotMatch(source, /\["threads", sdk\.session\.getState\(\)\.sessionId, threadsRequest\]/)
  assert.match(list, /ThreadListMore/)
  assert.match(controls, /IntersectionObserver/)
  assert.match(search, /mergeThreadPages/)
  assert.match(search, /cursor/)
})

test("thread list filters live in the URL so views stay shareable and steppable", () => {
  const list = readFileSync(new URL("../src/components/thread-list.tsx", import.meta.url), "utf8")
  const search = readFileSync(new URL("../src/lib/thread-search.ts", import.meta.url), "utf8")
  const status = readFileSync(new URL("../src/components/thread-status.tsx", import.meta.url), "utf8")
  assert.match(search, /export const THREAD_LIST_VIEWS/)
  assert.match(search, /defaultThreadListFilters: ThreadListFilters = \{ view: "mine", q: "", hidden: false \}/)
  assert.match(search, /export function parseThreadListFilters\(params: URLSearchParams\)/)
  assert.match(search, /export function serializeThreadListFilters\(filters: ThreadListFilters\)/)
  assert.match(list, /onReset=\{\(\) => onFiltersChange\(allThreadListFilters\)\}/)
  assert.ok((source.match(/search: location\.search/g) ?? []).length >= 5, "threads navigation carries the list filters")
  assert.match(status, /useLocation\(\)/)
  assert.match(status, /search: location\.search/)
})
