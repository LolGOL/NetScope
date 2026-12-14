import type { NetworkType, RadarWindow } from "./radar-model"
import { DataTable, StatusIndicator } from "./ui"

interface ScopeView {
  kind: "summary" | "region" | "isp"
  country?: string | null
  region?: string | null
  asn?: number | null
  netType?: NetworkType | "unknown" | null
}

interface Metrics {
  samples: string | null
  reporters: string | null
  successRatePct: number | null
  p50LatencyMs: number | null
}

const alignmentLabels = {
  sample_unconfirmed: "Alignment requires a reported sufficient sample.",
  scope_unconfirmed: "The response did not confirm all selected filters.",
  local_time_uncertain: "Available timestamps did not support UTC alignment.",
  no_overlap: "No eligible Radar bucket overlapped the recorded history.",
  overlap: "A Radar bucket overlapped the recorded history.",
}

const statusLabels = {
  disabled: "Radar was off at capture.",
  no_cache: "No Radar snapshot for the selected scope was cached at capture.",
  unavailable: "Radar was unavailable at capture.",
  view_only: "Server cache policy restricted the snapshot to the Dashboard.",
  expired: "Server cache policy prevented reuse of the expired snapshot.",
}

interface Snapshot {
  requestedScope: ScopeView
  returnedScope: ScopeView
  locationRedacted: boolean
  window: RadarWindow
  receivedAtMs: number | null
  httpDateMs: number | null
  updatedAtMs: number | null
  cacheAgeMs: number
  stale: boolean
  refreshFailed: boolean
  sufficiency: "insufficient" | "reported_sufficient" | "unknown"
  minReporters: number | null
  health: string | null
  totals: Metrics | null
  alignment: keyof typeof alignmentLabels
  buckets: {
    startMs: number
    endMs: number
    metrics: Metrics
    localEventCount: number
    localEventIds: number[]
  }[]
  dpi: {
    semantics: "unconfirmed_window_scope_and_threshold"
    symptoms: {
      symptom: "timeout" | "other" | "udp_failure" | "tls_sni_reset"
      count: string
      sharePct: number
    }[]
  } | null
}

export type ExternalRadarContext =
  | { status: keyof typeof statusLabels }
  | { status: "cached"; snapshot: Snapshot }

function scopeText(scope: ScopeView, redacted: boolean) {
  const kind = { summary: "Summary", region: "Region", isp: "ASN" }[scope.kind]
  const country =
    scope.kind === "summary" && !redacted
      ? scope.country === null
        ? "Global"
        : (scope.country ?? "Country unreported")
      : scope.country
  return [
    kind,
    country,
    scope.region ? `Region ${scope.region}` : null,
    scope.asn ? `AS${scope.asn}` : null,
    scope.netType,
  ]
    .filter(Boolean)
    .join(" · ")
}

function utc(value: number | null) {
  if (value === null) return "Unavailable"
  const date = new Date(value)
  return Number.isFinite(date.getTime()) ? date.toISOString() : "Unavailable"
}

function metricCells(values: Metrics) {
  return [
    values.samples ?? "—",
    values.reporters ?? "—",
    values.successRatePct === null ? "—" : `${values.successRatePct}%`,
    values.p50LatencyMs === null ? "—" : `${values.p50LatencyMs} ms`,
  ]
}

const metricColumns = ["Samples", "Reporters", "Success", "Median latency"]

export function IncidentRadar({ context }: { context?: ExternalRadarContext }) {
  if (context?.status !== "cached") {
    return (
      <>
        <h3>External Radar Context</h3>
        <p>
          {context
            ? statusLabels[context.status]
            : "This incident was saved before Radar context was recorded."}
        </p>
      </>
    )
  }
  const { snapshot } = context
  const sample = {
    insufficient: "Insufficient",
    reported_sufficient: "Reported sufficient",
    unknown: "Unknown",
  }[snapshot.sufficiency]
  const details = [
    [
      "Requested scope",
      scopeText(snapshot.requestedScope, snapshot.locationRedacted),
    ],
    [
      "Returned scope",
      scopeText(snapshot.returnedScope, snapshot.locationRedacted),
    ],
    ["Aggregation", snapshot.window],
    ["Sample", sample],
    ["Minimum reporters", snapshot.minReporters ?? "Unavailable"],
    ["Received (UTC)", utc(snapshot.receivedAtMs)],
    ["HTTP Date (UTC)", utc(snapshot.httpDateMs)],
    ["Server updated_at (UTC)", utc(snapshot.updatedAtMs)],
  ]
  return (
    <>
      <h3>External Radar Context</h3>
      <p className="incident-actions">
        <StatusIndicator tone={snapshot.stale ? "warning" : "neutral"}>
          {snapshot.stale ? "Stale copy" : "Fresh copy"} at capture
        </StatusIndicator>
        <span>Cache age {(snapshot.cacheAgeMs / 1000).toFixed(1)} s</span>
        {snapshot.refreshFailed && <span>Last refresh failed</span>}
      </p>
      <dl className="details">
        {details.map(([label, value]) => (
          <div className="detail" key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      {snapshot.locationRedacted && (
        <p>Country, region and ASN were omitted for export privacy.</p>
      )}
      {snapshot.totals && (
        <DataTable
          label="Radar aggregated metrics"
          headers={[...metricColumns, "Radar health"]}
          rows={[
            {
              key: "totals",
              cells: [...metricCells(snapshot.totals), snapshot.health ?? "—"],
            },
          ]}
        />
      )}
      <p className="source-notice">
        {alignmentLabels[snapshot.alignment]} Local network membership in the
        selected Radar scope and the cause of the incident are unknown.
      </p>
      {snapshot.buckets.length > 0 && (
        <DataTable
          label="Overlapping Radar buckets"
          headers={[
            "Start (UTC)",
            "End (UTC)",
            ...metricColumns,
            "Local events",
          ]}
          rows={snapshot.buckets.map((bucket) => ({
            key: String(bucket.startMs),
            cells: [
              utc(bucket.startMs),
              utc(bucket.endMs),
              ...metricCells(bucket.metrics),
              `${bucket.localEventCount}${
                bucket.localEventIds.length
                  ? " · " +
                    bucket.localEventIds.map((id) => `#${id}`).join(", ")
                  : ""
              }`,
            ],
          }))}
        />
      )}
      {snapshot.dpi && snapshot.dpi.symptoms.length > 0 && (
        <>
          <h4>DPI symptoms</h4>
          <p className="source-notice">
            Radar reports these symptoms with unconfirmed aggregation window,
            scope and threshold.
          </p>
          <DataTable
            label="Radar DPI symptoms"
            headers={["Symptom", "Count", "Share"]}
            rows={snapshot.dpi.symptoms.map((item) => ({
              key: item.symptom,
              cells: [item.symptom, item.count, `${item.sharePct}%`],
            }))}
          />
        </>
      )}
    </>
  )
}
