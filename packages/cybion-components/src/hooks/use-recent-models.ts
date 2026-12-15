import { useCallback, useState } from "react"

import { readRecentModels, recordRecentModel, rememberModel } from "../lib/recent-models"
import { useCybion } from "../provider"

/// Recently picked models, persisted in localStorage per signed-in user.
export function useRecentModels() {
  const { identity } = useCybion()
  const [models, setModels] = useState(() => readRecentModels(identity))
  const record = useCallback((model: string) => {
    recordRecentModel(identity, model)
    setModels((current) => rememberModel(current, model))
  }, [identity])
  return { models, record }
}
