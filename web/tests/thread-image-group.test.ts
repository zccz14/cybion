import assert from "node:assert/strict"
import test from "node:test"
import { readPackageSource } from "./package-source.ts"

test("the app thread view renders generated images inline with the zoomable preview", () => {
  const source = readPackageSource("components/history-message.tsx")
  assert.match(source, /const imageSource = generatedImageSource\(record\.payload\)/)
  assert.match(source, /<ImagePreview[\s\S]*source=\{imageSource\}[\s\S]*label=\{t\("generatedImage"\)\}/)
})
