import assert from "node:assert/strict"
import { test } from "node:test"
import {
  defaults,
  formatRate,
  observedInterface,
  orderInterfaces,
  parsePreferences,
} from "../src/presentation.ts"

const wired = {
  id: "1:1",
  name: "Wired",
  index: 11,
  kind: "hardware",
  status: "up",
}
const wireless = {
  id: "2:1",
  name: "Wireless",
  index: 5,
  kind: "hardware",
  status: "up",
}
const virtual = {
  id: "3:1",
  name: "Virtual",
  index: 2,
  kind: "software",
  status: "up",
}
const absent = {
  id: "4:1",
  name: "Absent",
  index: 1,
  kind: "hardware",
  status: "not present",
}

test("automatic selection prioritizes active hardware and resolves ties by index", () => {
  const items = [absent, virtual, wired, wireless]
  assert.deepEqual(orderInterfaces(items), [wireless, wired, virtual, absent])
  assert.equal(observedInterface(items, null), wireless)
  assert.equal(observedInterface([absent, virtual], null), virtual)
})

test("explicit selections survive reordering and never switch after disappearance", () => {
  assert.equal(observedInterface([wireless, virtual], virtual.id), virtual)
  assert.equal(observedInterface([wireless], virtual.id), undefined)
  assert.equal(observedInterface([wireless], "2:0"), undefined)
})

test("preferences recover from invalid storage without preserving unknown fields", () => {
  for (const value of [null, "{", "null", "[]", "42"]) {
    assert.deepEqual(parsePreferences(value), defaults)
  }
  assert.deepEqual(
    parsePreferences(
      '{"theme":"dark","sidebar":"small","units":"mbps","technical":true,"sample":3}',
    ),
    { theme: "dark", sidebar: "expanded", units: "mbps", technical: true },
  )
})

test("zero is an observation, with selectable rate units", () => {
  assert.equal(formatRate(null, "bytes"), "N/A")
  assert.equal(formatRate(0, "bytes"), "0 B/s")
  assert.equal(formatRate(1_000, "bytes"), "1 KB/s")
  assert.equal(formatRate(125_000, "mbps"), "1 Mbps")
})
