/// How many recently picked models the model picker keeps at its top. Five fits
/// the popover without turning "recent" into a second copy of the catalog.
export const RECENT_MODELS_LIMIT = 5

export function recentModelsKey(identity: string) {
  return `cybion.recent-models:${encodeURIComponent(identity)}`
}

/// The stored value is a plain MRU list of model names. A corrupt value is
/// treated as empty: the picker still offers the catalog, only the shortcut is
/// lost.
export function parseRecentModels(raw: string | null): string[] {
  if (raw === null) return []
  try {
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    const models = parsed.filter((item): item is string => typeof item === "string" && item !== "")
    return [...new Set(models)].slice(0, RECENT_MODELS_LIMIT)
  } catch {
    return []
  }
}

/// Most recently used first, each model once, capped.
export function rememberModel(models: string[], model: string): string[] {
  if (model === "") return models
  return [model, ...models.filter((item) => item !== model)].slice(0, RECENT_MODELS_LIMIT)
}

export function readRecentModels(identity: string): string[] {
  try {
    return parseRecentModels(localStorage.getItem(recentModelsKey(identity)))
  } catch {
    // RECOVERY: storage can be unavailable; the picker works without shortcuts.
    return []
  }
}

export function recordRecentModel(identity: string, model: string) {
  if (model === "") return
  try {
    const key = recentModelsKey(identity)
    const next = rememberModel(parseRecentModels(localStorage.getItem(key)), model)
    localStorage.setItem(key, JSON.stringify(next))
  } catch {
    // RECOVERY: storage can be unavailable; the current selection still stands.
  }
}
