import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import {
  metric,
  parseScope,
  radarError,
  radarStatus,
  scopeDraft,
  sufficiency,
  timelinePoints,
  timestamp,
  totalsValues,
} from "../src/radar-model.ts"

const summary = { kind: "summary", window: "24h", country: null }
const dashboardFixture = JSON.parse(
  readFileSync(
    new URL("./fixtures/radar-dashboard.json", import.meta.url),
    "utf8",
  ),
)

test("Radar filters use the operation contract and preserve a blank global default", () => {
  const draft = scopeDraft(summary)
  assert.deepEqual(parseScope(draft), summary)
  assert.deepEqual(
    parseScope({ ...draft, country: " zz ", region: "ignored" }),
    { ...summary, country: "ZZ" },
  )
  assert.deepEqual(
    parseScope({
      ...draft,
      kind: "region",
      region: "zz_demo",
      asn: "4294967295",
      netType: "mobile",
    }),
    {
      kind: "region",
      window: "24h",
      region: "ZZ_DEMO",
      asn: 4294967295,
      netType: "mobile",
    },
  )
  assert.deepEqual(
    parseScope({
      ...draft,
      kind: "isp",
      asn: "1",
      country: "zz",
      region: "zz-1",
    }),
    { kind: "isp", window: "24h", asn: 1, country: "ZZ", region: "ZZ-1" },
  )
  for (const asn of ["", "0", "4294967296", "1e2", "-1"]) {
    assert.throws(() => parseScope({ ...draft, kind: "isp", asn }), /ASN/)
  }
  assert.throws(() => parseScope({ ...draft, country: "Z*" }), /country/)
  assert.throws(
    () => parseScope({ ...draft, kind: "region", region: "unknown" }),
    /region/,
  )
})

test("suppressed placeholders and valid numeric zero have distinct presentations", () => {
  const placeholders = {
    insufficient_data: true,
    samples: 0,
    success_rate: 0,
    status: "healthy",
  }
  assert.equal(sufficiency(placeholders), "Insufficient sample")
  assert.equal(metric(totalsValues(placeholders).success_rate, "%"), "—")
  assert.equal(totalsValues(placeholders).status, undefined)
  assert.equal(
    metric(
      totalsValues({ ...placeholders, insufficient_data: false }).success_rate,
      "%",
    ),
    "0%",
  )
  assert.equal(metric(0), "0")
  assert.equal(metric(null), "—")
  assert.equal(sufficiency({}), "Sample sufficiency unknown")
  assert.match(timestamp(0), /^1970-/)
  const fixtureTotals = dashboardFixture.analytics.data.data.totals
  assert.equal(metric(totalsValues(fixtureTotals).success_rate, "%"), "0%")
})

test("Radar reports disabled, pending, loading, pause, stale and scoped failures", () => {
  const status = (status, pending = false, refreshing = false) =>
    radarStatus({ status, data: null, refreshing }, pending)
  assert.equal(status("disabled"), "Radar is off")
  assert.equal(status("waiting", true), "Request queued")
  assert.equal(status("waiting", true, true), "Loading")
  assert.equal(status("paused"), "Monitoring paused")
  assert.equal(status("stale"), "Snapshot is stale")
  assert.equal(status("unavailable"), "Request failed")
  assert.match(radarError({ kind: "transport" }, true), /Global summary/)
  assert.doesNotMatch(radarError({ kind: "transport" }), /Global summary/)
  assert.match(radarError({ kind: "http", status: 400 }), /filters/)
  assert.match(radarError({ kind: "http", status: 429 }), /429/)
})

test("Radar timeline separates omitted buckets, missing values, families and zero", () => {
  const buckets = [
    {
      bucket_start: 2700,
      success_rate: null,
      by_family: { synthetic: { success_rate: 0 } },
    },
    { bucket_start: 900, success_rate: 0 },
    { bucket_start: 3600, success_rate: 50 },
  ]
  const overall = timelinePoints(buckets, "1h", null)
  assert.deepEqual(
    overall.points.map(({ values }) => values.success_rate),
    [0, null, 50],
  )
  assert.equal(overall.gaps, 1)
  assert.equal(overall.missing, 1)
  const family = timelinePoints(buckets, "1h", "synthetic")
  assert.equal(family.missing, 2)
  assert.equal(family.points[1].values.success_rate, 0)
})
