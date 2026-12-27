// Coordinates manual read/unread toggles between the Thread List and an open
// Thread Conversation: marking an open Thread unread from either surface suppresses
// auto-read while the Thread stays open, and serializing writes per Thread prevents
// an in-flight auto-read from overtaking a subsequent manual mark-unread on the wire.

type UnreadIntentListener = (unread: boolean) => void

const listeners = new Map<string, Set<UnreadIntentListener>>()
const writeQueues = new Map<string, Promise<unknown>>()

export function subscribeManualUnreadIntent(threadId: string, listener: UnreadIntentListener): () => void {
  let set = listeners.get(threadId)
  if (!set) {
    set = new Set()
    listeners.set(threadId, set)
  }
  set.add(listener)
  return () => {
    set.delete(listener)
    if (set.size === 0) listeners.delete(threadId)
  }
}

export function notifyManualUnreadIntent(threadId: string, unread: boolean): void {
  const set = listeners.get(threadId)
  if (!set) return
  for (const listener of set) listener(unread)
}

export function enqueueThreadUnreadWrite<T>(threadId: string, run: () => Promise<T>): Promise<T> {
  const previous = writeQueues.get(threadId) ?? Promise.resolve()
  const next = previous.catch(() => undefined).then(run)
  const tracked = next.finally(() => {
    if (writeQueues.get(threadId) === tracked) writeQueues.delete(threadId)
  })
  writeQueues.set(threadId, tracked)
  return next
}
