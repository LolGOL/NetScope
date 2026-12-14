export const windows = ["1h", "6h", "24h", "7d", "30d"] as const
export type RadarWindow = (typeof windows)[number]
export type NetworkType = "all" | "fixed" | "mobile"
export type Scope =
  | { kind: "summary"; window: RadarWindow; country: string | null }
  | {
      kind: "region"
      window: RadarWindow
      region: string
      asn: number | null
      netType: NetworkType
    }
  | {
      kind: "isp"
      window: RadarWindow
      asn: number
      country: string | null
      region: string | null
    }

export interface RadarPreferences {
  enabled: boolean
  scope: Scope
}

export interface Metrics {
  samples?: number | null
  reporters?: number | null
  success_rate?: number | null
  p50_latency_ms?: number | null
}

interface Totals extends Metrics {
  insufficient_data?: boolean | null
  status?: string | null
  p50_connect_ms?: number | null
  avg_upload_mbps?: number | null
  avg_jitter_ms?: number | null
  avg_speed_ratio_pct?: number | null
  cleanliness_delta_pp?: number | null
}

export interface Bucket extends Metrics {
  bucket_start: number
  by_family?: Record<string, Metrics> | null
}

interface Analytics {
  window: RadarWindow
  totals: Totals
  min_reporters?: number | null
  updated_at?: number | null
  families?: (Metrics & { family: string })[] | null
  profiles?:
    | (Metrics & { profile_id: string; transport_family?: string | null })[]
    | null
  timeline?: Bucket[] | null
  dpi_profile?: {
    count: number
    rows: { symptom: string; count: number; share_pct: number }[]
  } | null
  network_options?: {
    count: number
    groups: Record<
      string,
      (Metrics & { key_id: string; avg_loss_pct?: number | null })[]
    >
  } | null
  server_outages?: number | null
  net_types?: number | null
  hourly_heatmap?: number | null
  daily_calendar?: number | null
  category_indices?: number | null
  anomalies?: number | null
  locations?: number | null
  shutdown_alert?: boolean | null
  isps?: number | null
  regions?: number | null
  regional_locations?: number | null
}

export type AnalyticsData =
  | { kind: "summary"; data: Analytics & { country_code?: string | null } }
  | {
      kind: "region"
      data: Analytics & {
        region: { region_code: string; country_code?: string | null }
        asn?: number | null
        net_type?: string | null
      }
    }
  | {
      kind: "isp"
      data: Analytics & {
        isp: { asn: number; country_code?: string | null }
        country_code?: string | null
        region_code?: string | null
      }
    }

export type VisibleNetwork = {
  kind: "visible_network"
  data: {
    country_code?: string | null
    region_code?: string | null
    asn?: number | null
    net_type_hint?: string | null
    is_datacenter?: boolean | null
  }
}

type Status =
  | "disabled"
  | "waiting"
  | "loading"
  | "available"
  | "insufficient"
  | "stale"
  | "unavailable"
  | "paused"
  | "stopped"
  | "contract_error"
type RadarError =
  | { kind: "contract" | "body_limit" | "timeout" | "transport" }
  | { kind: "http"; status: number }

export interface RadarView<T> {
  status: Status
  data: T | null
  receivedAtMs: number | null
  ageMs: number | null
  httpFresh: boolean | null
  error: RadarError | null
  refreshing: boolean
  stale: boolean
}

export interface Dashboard {
  preferences: RadarPreferences
  analytics: RadarView<AnalyticsData>
  network: RadarView<VisibleNetwork>
  backoffMs: number | null
  refreshPending: boolean
  networkPending: boolean
}

export interface Draft {
  kind: Scope["kind"]
  window: RadarWindow
  country: string
  region: string
  asn: string
  netType: NetworkType
}

export function scopeDraft(scope: Scope): Draft {
  return {
    kind: scope.kind,
    window: scope.window,
    country: "country" in scope ? (scope.country ?? "") : "",
    region: "region" in scope ? (scope.region ?? "") : "",
    asn: "asn" in scope ? (scope.asn?.toString() ?? "") : "",
    netType: scope.kind === "region" ? scope.netType : "all",
  }
}

export function parseScope(draft: Draft): Scope {
  const { kind, window, netType } = draft
  const country = kind !== "region" ? draft.country.trim() || null : null
  const region = kind !== "summary" ? draft.region.trim() || null : null
  const asnText = kind !== "summary" ? draft.asn.trim() : ""
  const asn = asnText ? Number(asnText) : null
  if (country && !/^[a-z]{2,4}$/i.test(country))
    throw new Error("Enter a country code with 2–4 letters.")
  if (
    region &&
    (!/^[a-z0-9_-]{2,16}$/i.test(region) || region.toLowerCase() === "unknown")
  )
    throw new Error(
      "Enter a region code with 2–16 letters, digits, hyphens or underscores. The code unknown is reserved.",
    )
  if (asn !== null && (!/^\d+$/.test(asnText) || asn < 1 || asn > 4294967295))
    throw new Error("Enter an ASN from 1 to 4294967295.")
  if (kind === "region") {
    if (!region) throw new Error("Enter a region code.")
    return { kind, window, region: region.toUpperCase(), asn, netType }
  }
  if (kind === "isp") {
    if (asn === null) throw new Error("Enter an ASN.")
    return {
      kind,
      window,
      asn,
      country: country?.toUpperCase() ?? null,
      region: region?.toUpperCase() ?? null,
    }
  }
  return { kind, window, country: country?.toUpperCase() ?? null }
}

const statusLabels: Record<Status, string> = {
  disabled: "Radar is off",
  waiting: "Waiting for a snapshot",
  loading: "Loading",
  available: "Snapshot received",
  insufficient: "Insufficient sample",
  stale: "Snapshot is stale",
  unavailable: "Request failed",
  paused: "Monitoring paused",
  stopped: "Monitoring stopped",
  contract_error: "Radar response rejected",
}

export function radarStatus(view: RadarView<unknown>, pending: boolean) {
  if (view.refreshing && !view.data) return statusLabels.loading
  if (pending && !view.refreshing && !view.data) return "Request queued"
  return statusLabels[view.status]
}

export function radarError(
  error: RadarError | null,
  global = false,
): string | null {
  if (!error) return null
  switch (error.kind) {
    case "transport":
      return global
        ? "Global summary could not reach Radar. You can try a country, region or ASN scope."
        : "The connection to Radar failed."
    case "timeout":
      return "Radar did not respond in time."
    case "contract":
      return "Radar returned an unexpected format, scope or window."
    case "body_limit":
      return "Radar returned more data than NetScope can accept."
    case "http":
      return error.status === 400
        ? "Radar rejected these filters (HTTP 400). Change the filters or turn Radar off and on."
        : `Radar returned HTTP ${error.status}.`
  }
}

const formatter = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 })
export function metric(value: number | null | undefined, unit = ""): string {
  return value == null ? "—" : formatter.format(value) + unit
}

export function sufficiency(totals: Totals) {
  if (totals.insufficient_data === true) return "Insufficient sample"
  if (totals.insufficient_data === false)
    return "Radar reports sufficient sample"
  return "Sample sufficiency unknown"
}

export function totalsValues(totals: Totals): Totals {
  if (totals.insufficient_data === true) return {}
  return {
    ...totals,
    status: totals.insufficient_data === false ? totals.status : undefined,
  }
}

export function timestamp(seconds: number | null | undefined) {
  if (seconds == null) return "—"
  const time = new Date(seconds * 1000)
  return Number.isFinite(time.getTime())
    ? time.toISOString().replace("T", " ").slice(0, -5) + " UTC"
    : "—"
}

export function timelinePoints(
  buckets: Bucket[],
  window: RadarWindow,
  family: string | null,
) {
  const step = window === "1h" || window === "6h" ? 900 : 3600
  const points = [...buckets]
    .sort((a, b) => a.bucket_start - b.bucket_start)
    .map((bucket) => ({
      at: bucket.bucket_start,
      values: family === null ? bucket : bucket.by_family?.[family],
    }))
  const missing = points.filter(
    (point) => point.values?.success_rate == null,
  ).length
  const gaps = points.filter(
    (point, index) => index > 0 && point.at - points[index - 1].at > step,
  ).length
  return { points, gaps, missing, step }
}
