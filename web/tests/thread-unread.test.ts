import assert from "node:assert/strict"
import test from "node:test"
import { enqueueThreadUnreadWrite, notifyManualUnreadIntent, subscribeManualUnreadIntent } from "../src/lib/thread-unread.ts"

test("manual unread intents reach only active subscribers for that Thread", () => {
  const eventsA: boolean[] = []
  const eventsB: boolean[] = []
  const unsubA = subscribeManualUnreadIntent("thread-a", (unread) => eventsA.push(unread))
  const unsubB = subscribeManualUnreadIntent("thread-b", (unread) => eventsB.push(unread))
  notifyManualUnreadIntent("thread-a", true)
  notifyManualUnreadIntent("thread-b", false)
  unsubA()
  notifyManualUnreadIntent("thread-a", false)
  unsubB()
  assert.deepEqual(eventsA, [true])
  assert.deepEqual(eventsB, [false])
})

test("per-thread unread writes run sequentially even when an earlier write fails", async () => {
  const order: string[] = []
  let releaseFirst!: () => void
  const firstGate = new Promise<void>((resolve) => { releaseFirst = resolve })

  const first = enqueueThreadUnreadWrite("thread-seq", async () => {
    order.push("first:start")
    await firstGate
    order.push("first:fail")
    throw new Error("network blip")
  })
  const second = enqueueThreadUnreadWrite("thread-seq", async () => {
    order.push("second:run")
    return "unread"
  })
  const other = enqueueThreadUnreadWrite("thread-other", async () => {
    order.push("other:run")
    return "independent"
  })

  assert.equal(await other, "independent")
  assert.deepEqual(order, ["first:start", "other:run"])
  releaseFirst()
  await assert.rejects(first, /network blip/)
  assert.equal(await second, "unread")
  assert.deepEqual(order, ["first:start", "other:run", "first:fail", "second:run"])
})
