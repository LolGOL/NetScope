import { memo, useContext, useEffect, useMemo, useRef, useState } from "react"
import {
  metric,
  sufficiency,
  timelinePoints,
  timestamp,
  totalsValues,
} from "./radar-model"
import type {
  AnalyticsData,
  Bucket,
  Metrics,
  RadarView,
  RadarWindow,
  Scope,
} from "./radar-model"
import {
  Card,
  DataTable,
  EmptyState,
  ExpandableSection,
  PreferencesContext,
} from "./ui"

type Optional = string | number | null | undefined
function echo(value: Optional) {
  return value === undefined
    ? "Not reported"
    : value === null
      ? "None reported"
      : value
}

function requested(scope: Scope) {
  switch (scope.kind) {
    case "summary":
      return scope.country === null
        ? "Global summary"
        : "Country " + scope.country
    case "region":
      return `Region ${scope.region} · ASN ${scope.asn ?? "any"} · ${scope.netType}`
    case "isp":
      return `ASN ${scope.asn} · country ${scope.country ?? "any"} · region ${scope.region ?? "any"}`
  }
}

function returned(result: AnalyticsData) {
  switch (result.kind) {
    case "summary":
      return "Summary · country " + echo(result.data.country_code)
    case "region": {
      const { region, asn, net_type } = result.data
      return `Region ${region.region_code} · country ${echo(region.country_code)} · ASN ${echo(asn)} · type ${echo(net_type)}`
    }
    case "isp": {
      const { isp, country_code, region_code } = result.data
      return `ASN ${isp.asn} · country filter ${echo(country_code)} · region filter ${echo(region_code)}`
    }
  }
}

export function RadarQuality({
  view,
  scope,
}: {
  view: RadarView<AnalyticsData>
  scope: Scope
}) {
  const result = view.data
  const analytics = result?.data
  return (
    <Card title="Data quality">
      <dl className="radar-facts">
        <div>
          <dt>Requested scope</dt>
          <dd>{requested(scope)}</dd>
        </div>
        <div>
          <dt>Returned scope</dt>
          <dd>{result ? returned(result) : "—"}</dd>
        </div>
        <div>
          <dt>Requested window</dt>
          <dd>{scope.window}</dd>
        </div>
        <div>
          <dt>Returned aggregation window</dt>
          <dd>{analytics?.window ?? "—"}</dd>
        </div>
        <div>
          <dt>Received</dt>
          <dd>
            {timestamp(
              view.receivedAtMs === null ? null : view.receivedAtMs / 1000,
            )}
          </dd>
        </div>
        <div>
          <dt>Local cache age</dt>
          <dd>
            {metric(
              view.ageMs === null ? null : Math.floor(view.ageMs / 1000),
              " s",
            )}
          </dd>
        </div>
        <div>
          <dt>HTTP freshness</dt>
          <dd>
            {view.httpFresh == null
              ? "—"
              : view.httpFresh
                ? "Within freshness period"
                : "Freshness period expired"}
          </dd>
        </div>
        <div>
          <dt>Server updated_at</dt>
          <dd>{timestamp(analytics?.updated_at)}</dd>
        </div>
        <div>
          <dt>Sample sufficiency</dt>
          <dd>{analytics ? sufficiency(analytics.totals) : "—"}</dd>
        </div>
        <div>
          <dt>Minimum sources reported by Radar</dt>
          <dd>{metric(analytics?.min_reporters)}</dd>
        </div>
      </dl>
      {analytics && (
        <p className="message">
          Receipt time and server update time do not establish when the
          underlying measurements arrived at Radar.
        </p>
      )}
      {view.stale && (
        <p className="message">
          The snapshot has expired locally. A previous copy is shown when its
          cache policy permits it.
        </p>
      )}
    </Card>
  )
}

const metricHeaders = [
  "Attempts",
  "Unique sources",
  "Success (%)",
  "Median latency (ms)",
]
function cells(item?: Metrics) {
  return [
    metric(item?.samples),
    metric(item?.reporters),
    metric(item?.success_rate),
    metric(item?.p50_latency_ms),
  ]
}

function rowsState(rows: unknown[] | null | undefined) {
  return rows === undefined
    ? "Radar omitted this block."
    : rows === null
      ? "Radar returned no value for this block."
      : "Radar returned zero rows. Sample suppression may apply."
}

export const RadarResults = memo(function RadarResults({
  result,
  active,
}: {
  result: AnalyticsData
  active: boolean
}) {
  const analytics = result.data
  const {
    totals,
    families,
    profiles,
    timeline,
    dpi_profile: dpi,
    network_options: options,
  } = analytics
  const suppressed = totals.insufficient_data === true
  const values = totalsValues(totals)
  const blocks = {
    "Server outages": analytics.server_outages,
    "Network types": analytics.net_types,
    "Hourly heatmap": analytics.hourly_heatmap,
    "Daily calendar": analytics.daily_calendar,
    "Category indices": analytics.category_indices,
    Anomalies: analytics.anomalies,
    Locations: analytics.locations,
    "Regional locations": analytics.regional_locations,
    Regions: analytics.regions,
    ISPs: analytics.isps,
    "Shutdown alert": analytics.shutdown_alert,
  }
  return (
    <>
      <Card title="Summary statistics">
        {suppressed && (
          <p className="message" role="status">
            Radar reports insufficient data. Aggregate counters and success
            values are suppressed.
          </p>
        )}
        <dl className="radar-facts radar-metrics">
          <div>
            <dt>Attempts</dt>
            <dd>{metric(values.samples)}</dd>
          </div>
          <div>
            <dt>Unique sources</dt>
            <dd>{metric(values.reporters)}</dd>
          </div>
          <div>
            <dt>Weighted success</dt>
            <dd>{metric(values.success_rate, "%")}</dd>
          </div>
        </dl>
        {!suppressed && (
          <ExpandableSection label="More statistics">
            <dl className="radar-facts">
              <div>
                <dt>Status reported by Radar</dt>
                <dd>{values.status ?? "—"}</dd>
              </div>
              <div>
                <dt>Median latency</dt>
                <dd>{metric(values.p50_latency_ms, " ms")}</dd>
              </div>
              <div>
                <dt>Median connect time</dt>
                <dd>{metric(values.p50_connect_ms, " ms")}</dd>
              </div>
              <div>
                <dt>Mean upload</dt>
                <dd>{metric(values.avg_upload_mbps, " Mbps")}</dd>
              </div>
              <div>
                <dt>Mean jitter</dt>
                <dd>{metric(values.avg_jitter_ms, " ms")}</dd>
              </div>
              <div>
                <dt>Mean speed ratio</dt>
                <dd>{metric(values.avg_speed_ratio_pct, "%")}</dd>
              </div>
              <div>
                <dt>Cleanliness delta</dt>
                <dd>{metric(values.cleanliness_delta_pp, " pp")}</dd>
              </div>
            </dl>
          </ExpandableSection>
        )}
      </Card>
      <Card title="Success over time">
        {suppressed || !timeline?.length ? (
          <EmptyState>
            {suppressed
              ? "Timeline suppressed for this sample."
              : rowsState(timeline)}
          </EmptyState>
        ) : (
          <RadarTimeline
            key={JSON.stringify([
              result.kind,
              returned(result),
              analytics.window,
            ])}
            buckets={timeline}
            window={analytics.window}
            active={active}
          />
        )}
      </Card>
      <Card title="Transport families">
        {suppressed || !families?.length ? (
          <EmptyState>
            {suppressed
              ? "Family metrics suppressed for this sample."
              : rowsState(families)}
          </EmptyState>
        ) : (
          <DataTable
            label="Transport families"
            headers={["Family", ...metricHeaders]}
            rows={families.map((item, index) => ({
              key: String(index),
              cells: [item.family, ...cells(item)],
            }))}
          />
        )}
      </Card>
      <Card title="Transport profiles">
        {suppressed || !profiles?.length ? (
          <EmptyState>
            {suppressed
              ? "Profile metrics suppressed for this sample."
              : rowsState(profiles)}
          </EmptyState>
        ) : (
          <DataTable
            label="Transport profiles"
            headers={["Profile", "Family", ...metricHeaders]}
            rows={profiles.map((item, index) => ({
              key: String(index),
              cells: [item.profile_id, item.transport_family, ...cells(item)],
            }))}
          />
        )}
      </Card>
      <Card title="DPI symptoms">
        <p className="message">
          Radar reports observed symptoms. This block’s window, scope and sample
          threshold are unconfirmed.
        </p>
        {dpi?.rows.length ? (
          <DataTable
            label="DPI symptoms"
            headers={["Symptom", "Observations", "Reported share (%)"]}
            rows={dpi.rows.map((item, index) => ({
              key: String(index),
              cells: [item.symptom, metric(item.count), metric(item.share_pct)],
            }))}
          />
        ) : (
          <EmptyState>
            {dpi?.count
              ? "No rows match the known symptom fields."
              : rowsState(dpi?.rows ?? (dpi === null ? null : undefined))}
          </EmptyState>
        )}
        {dpi && dpi.rows.length < dpi.count && (
          <p className="message">
            {dpi.count - dpi.rows.length} rows have an unrecognized format.
          </p>
        )}
      </Card>
      <Card title="Additional network indicators">
        <p className="message">
          These blocks have an unconfirmed window, scope and sample threshold.
        </p>
        {options && (
          <p className="message">
            {options.count} groups returned. The tables show rows with
            recognized fields.
          </p>
        )}
        {options &&
        Object.values(options.groups).some((rows) => rows.length > 0) ? (
          Object.entries(options.groups)
            .filter(([, rows]) => rows.length)
            .map(([group, rows]) => (
              <ExpandableSection
                key={group}
                label={group + " · " + rows.length + " rows"}
                technical={false}
              >
                <DataTable
                  label={group}
                  headers={["Indicator", ...metricHeaders, "Mean loss (%)"]}
                  rows={rows.map((item, index) => ({
                    key: String(index),
                    cells: [
                      item.key_id,
                      ...cells(
                        suppressed ? { ...item, success_rate: null } : item,
                      ),
                      metric(item.avg_loss_pct),
                    ],
                  }))}
                />
              </ExpandableSection>
            ))
        ) : (
          <EmptyState>
            {options === undefined
              ? "Radar omitted this block."
              : "No recognized indicator rows."}
          </EmptyState>
        )}
        <ExpandableSection label="Other response blocks" technical={false}>
          <p className="message">
            Window and scope are unconfirmed. Counts describe returned rows.
          </p>
          <dl className="radar-facts">
            {Object.entries(blocks).map(([name, value]) => (
              <div key={name}>
                <dt>{name}</dt>
                <dd>
                  {value === true
                    ? "Present"
                    : echo(value === false ? null : value)}
                </dd>
              </div>
            ))}
          </dl>
        </ExpandableSection>
      </Card>
    </>
  )
})

function RadarTimeline({
  buckets,
  window: aggregation,
  active,
}: {
  buckets: Bucket[]
  window: RadarWindow
  active: boolean
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const { theme } = useContext(PreferencesContext)
  const [selected, setSelected] = useState("")
  const families = useMemo(
    () =>
      [
        ...new Set(
          buckets.flatMap((bucket) => Object.keys(bucket.by_family ?? {})),
        ),
      ].sort(),
    [buckets],
  )
  const family = families.includes(selected) ? selected : ""
  const { points, gaps, missing, step } = useMemo(
    () => timelinePoints(buckets, aggregation, family || null),
    [buckets, aggregation, family],
  )
  const start = points[0].at
  const end = points[points.length - 1].at
  useEffect(() => {
    if (!active) return
    const element = canvas.current
    const context = element?.getContext("2d")
    if (!element || !context) return
    const scheme = matchMedia("(prefers-color-scheme: dark)")
    let dpi = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
    const draw = () => {
      const { width, height } = element.getBoundingClientRect()
      if (!width || !height) return
      const scale = window.devicePixelRatio
      element.width = Math.round(width * scale)
      element.height = Math.round(height * scale)
      context.setTransform(scale, 0, 0, scale, 0, 0)
      const style = getComputedStyle(element)
      const x = (at: number) =>
        start === end
          ? width / 2
          : 3 + ((at - start) / (end - start)) * (width - 6)
      const y = (pct: number) => height - 3 - (pct / 100) * (height - 6)
      context.strokeStyle = style.getPropertyValue("--border")
      context.beginPath()
      for (const pct of [0, 25, 50, 75, 100]) {
        context.moveTo(0, y(pct))
        context.lineTo(width, y(pct))
      }
      context.stroke()
      context.strokeStyle = context.fillStyle =
        style.getPropertyValue("--accent")
      context.lineWidth = 1.75
      context.beginPath()
      let previous: number | undefined
      for (const { at, values } of points) {
        const rate = values?.success_rate
        if (rate == null) {
          previous = undefined
          continue
        }
        if (previous !== undefined && at - previous === step)
          context.lineTo(x(at), y(rate))
        else context.moveTo(x(at), y(rate))
        context.fillRect(x(at) - 1.5, y(rate) - 1.5, 3, 3)
        previous = at
      }
      context.stroke()
    }
    const changeDpi = () => {
      dpi.removeEventListener("change", changeDpi)
      dpi = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
      dpi.addEventListener("change", changeDpi)
      draw()
    }
    const resize = new ResizeObserver(draw)
    resize.observe(element)
    scheme.addEventListener("change", draw)
    dpi.addEventListener("change", changeDpi)
    draw()
    return () => {
      resize.disconnect()
      scheme.removeEventListener("change", draw)
      dpi.removeEventListener("change", changeDpi)
    }
  }, [active, points, step, start, end, theme])

  return (
    <>
      {!!families.length && (
        <label className="form-field radar-series">
          Series
          <select
            value={family}
            onChange={(event) => setSelected(event.currentTarget.value)}
          >
            <option value="">Overall</option>
            {families.map((name) => (
              <option key={name}>{name}</option>
            ))}
          </select>
        </label>
      )}
      <figure className="traffic-chart">
        <figcaption>Success rate · UTC bucket starts</figcaption>
        <div className="chart-scale">
          <span>100%</span>
          <span>50%</span>
          <span>0%</span>
        </div>
        <div className="chart-plot">
          <canvas
            ref={canvas}
            role="img"
            aria-label="Radar success by time bucket. Values are also available in the table below."
          />
          {missing === points.length && (
            <span className="chart-empty">
              No success values in this series
            </span>
          )}
        </div>
        <div className="chart-time radar-chart-time">
          <span>{timestamp(start)}</span>
          {start !== end && <span>{timestamp(end)}</span>}
        </div>
      </figure>
      <p className="message">
        {gaps} gaps between returned buckets · {missing} returned buckets
        without a success value. Bucket step {step / 60} min.
      </p>
      <ExpandableSection label="Bucket values" technical={false}>
        <DataTable
          label="Radar time buckets"
          headers={["Bucket start (UTC)", ...metricHeaders]}
          rows={points.map(({ at, values }, index) => ({
            key: String(index),
            cells: [timestamp(at), ...cells(values)],
          }))}
        />
      </ExpandableSection>
    </>
  )
}
