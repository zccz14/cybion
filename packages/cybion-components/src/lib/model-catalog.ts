/// One catalog as `GET /api/integrations/upstreams/models` answers it. There is
/// one endpoint per account, so a catalog carries no id: the name says which
/// host answered and nothing downstream has to tell two of them apart.
export type ModelCatalog = {
  name: string
  models: string[]
  error: string | null
}

/// One Manual the picker can offer: the ids `GET /api/manual-summaries`
/// answers with, and nothing else about the Manual.
export type ManualChoice = { manual_id: string; name: string }

// A model is chosen by name, and that name is the whole selection: nothing else
// qualifies it, so the option value and the saved setting are the same string.
export function modelSelection(model: string) {
  return model
}

export function parseModelSelection(value: string) {
  return { model: value }
}

// The account's endpoint owns its catalog, but a thread saved earlier must stay
// selectable even after the endpoint stops reporting the model.
export function modelGroups(catalogs: ModelCatalog[] | undefined, model: string) {
  const groups = catalogs ?? []
  if (!model || groups.some((group) => group.models.includes(model))) return groups
  if (groups.length === 0) return [{ name: "", models: [model], error: null }]
  return groups.map((group, index) => index === 0 ? { ...group, models: [model, ...group.models] } : group)
}

// Recently used models that the catalog still offers move into their own group
// and leave the upstream groups, so each model appears exactly once in the list.
export function splitRecentModels(groups: ModelCatalog[], recent: string[]) {
  const available = new Set(groups.flatMap((group) => group.models))
  const recentModels = recent.filter((model) => available.has(model))
  const moved = new Set(recentModels)
  return {
    recent: recentModels,
    groups: groups
      .map((group) => ({ ...group, models: group.models.filter((model) => !moved.has(model)) }))
      .filter((group) => group.models.length > 0 || group.error !== null),
  }
}

// Image generation and speech-to-text run over the account's endpoint, so their
// options are its catalogs; saved values stay selectable even when the endpoint
// stops reporting them.
export function imageModelOptions(catalogs: ModelCatalog[] | undefined, values: (string | null)[]) {
  const models = new Set<string>()
  for (const group of catalogs ?? []) for (const model of group.models) models.add(model)
  for (const value of values) if (value) models.add(value)
  return [...models]
}
