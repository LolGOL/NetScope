import { useState } from "react"
import { strings } from "./strings"
import {
  Card,
  DataTable,
  EmptyState,
  ErrorState,
  ExpandableSection,
  StatusIndicator,
  Tooltip,
} from "./ui"
import type { ReactNode } from "react"
import { getVpnSnapshot } from "./ipc"
import type {
  DiagnosticKind,
  JournalStatus,
  VpnCounters,
  VpnError,
  VpnEventKind,
  VpnSnapshot,
  VpnSource,
} from "./ipc"
import { Timestamp, useLocalSnapshot } from "./network"

export function useVpnSnapshot(enabled: boolean) {
  return useLocalSnapshot(getVpnSnapshot, enabled)
}

type Props = ReturnType<typeof useVpnSnapshot>

const availability = {
  checking: "Detecting StealthSurf…",
  not_installed: "Not available",
  cli_missing: "StealthSurf CLI unavailable",
  unavailable: "MCP unavailable",
  ready: "MCP available",
} satisfies Record<VpnSnapshot["availability"], string>

const errors: Record<VpnError, string> = {
  spawn: "Could not start the CLI",
  io: "Transport I/O failed",
  closed: "The CLI closed the transport",
  timeout: "Request timed out",
  malformed: "Invalid response",
  schema: "Unsupported response data",
  frame_limit: "Response limit exceeded",
  protocol: "Unsupported protocol",
  tool_missing: "Tool unavailable",
  rejected: "Request rejected by the local server",
}

const eventLabels: Record<VpnEventKind, string> = {
  session_changed: "VPN session observed or changed",
  disconnected: "VPN disconnected",
  status_changed: "VPN status changed",
  source_available: "MCP became available",
  source_unavailable: "MCP became unavailable",
  counters_reset: "Traffic counters reset",
  measurement_gap: "Traffic measurement interrupted",
}

const diagnosticLabels: Record<DiagnosticKind, string> = {
  dns_timeout: "DNS timeout",
  dns_empty_response: "DNS empty response",
  connection_reset: "Connection reset",
  eof: "EOF",
  transport_error: "Transport error",
  reconnect: "Reconnect",
  unknown: "Unclassified warning or error",
}

const diagnosticSources = {
  xray: "Xray log",
  ferrum: "Ferrum log",
  sing_box_tun: "sing-box TUN log",
  vendor_journal: "StealthSurf Connection Log",
} as const

const directions = [
  ["down", "VPN Download"],
  ["up", "VPN Upload"],
  ["directDown", "Direct Download"],
  ["directUp", "Direct Upload"],
] as const satisfies readonly (readonly [keyof VpnCounters, string])[]

function counter(value: string | null | undefined) {
  return value == null ? "N/A" : BigInt(value).toLocaleString()
}

function booleanLabel(value: boolean | null | undefined) {
  return value == null ? "N/A" : value ? "On" : "Off"
}

function Fields({ rows }: { rows: readonly (readonly [string, ReactNode])[] }) {
  return (
    <dl className="details">
      {rows.map(([name, value]) => (
        <div className="detail" key={name}>
          <dt>{name}</dt>
          <dd>{value ?? strings.unavailable}</dd>
        </div>
      ))}
    </dl>
  )
}

function Freshness({ source }: { source: VpnSource }) {
  const label = source.error
    ? errors[source.error]
    : source.lastSuccessAtMs === null
      ? "No sample"
      : source.stale
        ? "Stale"
        : "Current"
  return (
    <StatusIndicator
      tone={
        source.lastSuccessAtMs === null
          ? source.error
            ? "error"
            : "neutral"
          : source.stale
            ? "warning"
            : source.error
              ? "error"
              : "good"
      }
    >
      {label}
      {source.lastSuccessAtMs !== null && (
        <>
          {" "}
          · <Timestamp value={source.lastSuccessAtMs} />
        </>
      )}
      {source.durationMs !== null && <> · {source.durationMs.toFixed(1)} ms</>}
    </StatusIndicator>
  )
}

function WaitMessage({ ipcError }: { ipcError: boolean }) {
  return (
    <p className="panel message" role={ipcError ? "alert" : "status"}>
      {ipcError
        ? "Could not read the VPN snapshot. Retrying…"
        : "Waiting for the VPN collector…"}
    </p>
  )
}

export function VpnOverview({ snapshot, ipcError }: Props) {
  const state = snapshot
    ? snapshot.paused
      ? "Paused"
      : availability[snapshot.availability]
    : ipcError
      ? "Snapshot unavailable"
      : "Detecting StealthSurf…"
  const status = snapshot?.status
  const stale = snapshot?.statusSource.stale
  return (
    <Card
      title="StealthSurf VPN"
      aside={
        <StatusIndicator
          tone={
            status?.phase === "connected" && !stale
              ? "good"
              : stale
                ? "warning"
                : "neutral"
          }
        >
          {status?.phase
            ? `${status.phase}${stale ? " (last observed)" : ""}`
            : "Unknown"}
        </StatusIndicator>
      }
    >
      <p className="source-notice">
        {state}
        {snapshot?.statusSource.lastSuccessAtMs != null && (
          <>
            {" "}
            · <Timestamp value={snapshot.statusSource.lastSuccessAtMs} />
          </>
        )}
      </p>
    </Card>
  )
}

export function VpnView({ snapshot, ipcError }: Props) {
  if (!snapshot) return <WaitMessage ipcError={ipcError} />
  const { status, settings } = snapshot
  return (
    <>
      <Card
        title="VPN connection"
        aside={<Freshness source={snapshot.statusSource} />}
      >
        <Fields
          rows={[
            [
              "Source",
              snapshot.paused ? "Paused" : availability[snapshot.availability],
            ],
            ["Phase", status?.phase ?? "Unknown"],
            ["Health", status?.health],
            [
              "Client version",
              status?.clientVersion ?? snapshot.installedVersion,
            ],
          ]}
        />
        {!status && (
          <p className="source-notice">
            StealthSurf has supplied no connection status.
          </p>
        )}
        {status && snapshot.statusSource.stale && (
          <p className="source-notice">{strings.stale}</p>
        )}
      </Card>
      <VpnTraffic snapshot={snapshot} />
      <Card title="Active session">
        <Fields
          rows={[
            ["VPN mode", status?.mode],
            ["Active transport", status?.transport],
            [
              "Session started",
              status?.connectedAtMs == null ? null : (
                <Timestamp value={status.connectedAtMs} />
              ),
            ],
          ]}
        />
        <ExpandableSection label="Session details">
          <Fields
            rows={[
              ["Engine", status?.engine],
              ["Engine version", status?.engineVersion],
              [
                "Generation",
                <>
                  <Tooltip label={status?.generation ?? "Unknown"}>
                    {strings.generation}
                  </Tooltip>
                </>,
              ],
              ["Active MTU", status?.mtu],
              ["Active TUN stack", status?.tunStack],
              [
                "Kill Switch blocking",
                booleanLabel(status?.killSwitchBlocking),
              ],
            ]}
          />
        </ExpandableSection>
      </Card>
      <Card
        title="Saved tunnel settings"
        aside={<Freshness source={snapshot.settingsSource} />}
      >
        <p className="source-notice">
          Saved values apply when StealthSurf uses these tunnel settings.{" "}
          <Tooltip label="MTU">{strings.mtu}</Tooltip>
        </p>
        <Fields
          rows={[
            ["MTU", settings?.mtu],
            ["Automatic MTU", booleanLabel(settings?.mtuAuto)],
            ["TUN stack", settings?.tunStack],
            ["Kill Switch", booleanLabel(settings?.killSwitch)],
          ]}
        />
      </Card>
      <VpnEvents snapshot={snapshot} />
    </>
  )
}

function VpnTraffic({ snapshot }: { snapshot: VpnSnapshot }) {
  const { trafficSource, trafficTotals, history } = snapshot
  return (
    <section
      className="panel network-panel"
      aria-labelledby="vpn-traffic-heading"
    >
      <div className="panel-header">
        <h2 id="vpn-traffic-heading">Traffic counters</h2>
        <Freshness source={trafficSource} />
      </div>
      <p className="source-notice">
        Raw MCP totals and samples. Units and the scope of the VPN columns are
        unverified.
        {snapshot.trafficSplit === false &&
          " Separate direct readings are unavailable."}
      </p>
      <Fields
        rows={[
          ...directions.map(
            ([key, label]) =>
              [
                label,
                counter(trafficSource.stale ? null : trafficTotals?.[key]),
              ] as const,
          ),
          ["Totals since", <Timestamp value={snapshot.trafficSinceMs} />],
        ]}
      />
      {history.length > 0 && (
        <ExpandableSection
          label={`Recent MCP measurements (${history.length})`}
        >
          <div className="table-scroll vpn-table">
            <table>
              <thead>
                <tr>
                  <th scope="col">Time</th>
                  {directions.map(([key, label]) => (
                    <th scope="col" key={key}>
                      {label}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {history
                  .slice()
                  .reverse()
                  .map(({ atMs, values }) => (
                    <tr key={atMs}>
                      <td>
                        <Timestamp value={atMs} />
                      </td>
                      {directions.map(([key]) => (
                        <td key={key}>{counter(values[key])}</td>
                      ))}
                    </tr>
                  ))}
              </tbody>
            </table>
          </div>
        </ExpandableSection>
      )}
    </section>
  )
}

function VpnEvents({ snapshot }: { snapshot: VpnSnapshot }) {
  return (
    <>
      <section
        className="panel network-panel"
        aria-labelledby="vpn-diagnostics-heading"
      >
        <header className="panel-header">
          <h2 id="vpn-diagnostics-heading">Source diagnostics</h2>
        </header>
        <p className="source-notice">
          <Tooltip label="MCP">{strings.mcp}</Tooltip> protocol{" "}
          {snapshot.mcpVersion ?? strings.unavailable}
          {snapshot.mcpError && <> · {errors[snapshot.mcpError]}</>}
        </p>
        <p className="source-notice">
          {snapshot.localLogsReadable} of 3 supported local log files readable.
          Local log times show when NetScope observed the line.
        </p>
        {snapshot.diagnostics.length === 0 ? (
          <p className="source-notice">No diagnostic events observed.</p>
        ) : (
          <ul className="vpn-event-list">
            {snapshot.diagnostics
              .slice()
              .reverse()

              .map((row, index) => (
                <li key={row.atMs + "-" + row.kind + "-" + index}>
                  <Timestamp value={row.atMs} /> ·{" "}
                  {diagnosticSources[row.source]} · {diagnosticLabels[row.kind]}
                </li>
              ))}
          </ul>
        )}
      </section>
      <section
        className="panel network-panel"
        aria-labelledby="vpn-events-heading"
      >
        <header className="panel-header">
          <h2 id="vpn-events-heading">Recent events</h2>
        </header>
        {snapshot.events.length === 0 ? (
          <p className="source-notice">No events observed.</p>
        ) : (
          <ul className="vpn-event-list">
            {snapshot.events
              .slice()
              .reverse()
              .map((event, index) => (
                <li key={event.atMs + "-" + event.kind + "-" + index}>
                  <Timestamp value={event.atMs} /> · {eventLabels[event.kind]}
                  {event.phase && <> · {event.phase}</>}
                  {event.health && <> · {event.health}</>}
                  {event.engine && <> · {event.engine}</>}
                  {event.generation && <> · generation {event.generation}</>}
                </li>
              ))}
          </ul>
        )}
      </section>
    </>
  )
}

function JournalCoverage({
  label,
  journal,
  source,
}: {
  label: string
  journal: JournalStatus
  source: VpnSource
}) {
  return (
    <p className="source-notice">
      <strong>{label}</strong> · <Freshness source={source} />
      {journal.enabled === false && <> · Logging off</>}
      {source.lastSuccessAtMs !== null && (
        <>
          {" "}
          · {journal.received} usable rows
          {journal.matched !== null && " / " + journal.matched + " matched"}
        </>
      )}
      {journal.uncertain && <> · Possible gaps</>}
    </p>
  )
}

export function VpnConnections({ snapshot, ipcError }: Props) {
  const [route, setRoute] = useState("")
  const [diagnostic, setDiagnostic] = useState("")
  if (!snapshot)
    return ipcError ? (
      <ErrorState>Could not read the connection log. Retrying…</ErrorState>
    ) : (
      <WaitMessage ipcError={false} />
    )
  const categories = [
    ...new Set(
      snapshot.routes.map((row) => row.route).filter((value) => value !== null),
    ),
  ].sort()
  const rows = snapshot.routes
    .slice()
    .reverse()
    .filter(
      (row) =>
        (!route || row.route === route) &&
        (!diagnostic || (diagnostic === "with" ? row.error : !row.error)),
    )
  return (
    <Card
      title="StealthSurf Connection Log"
      aside={
        <StatusIndicator>
          {snapshot.paused ? "Paused" : availability[snapshot.availability]}
        </StatusIndicator>
      }
    >
      <p className="source-notice">
        This journal covers routing observations reported by StealthSurf.
        Coverage of system TCP/UDP connections is unavailable.
      </p>
      <JournalCoverage
        label="Routes"
        journal={snapshot.connectionLog}
        source={snapshot.connectionSource}
      />
      <JournalCoverage
        label="DNS"
        journal={snapshot.dnsLog}
        source={snapshot.dnsSource}
      />
      <div className="filters">
        <label className="form-field">
          Route category
          <select
            value={route}
            onChange={(event) => setRoute(event.target.value)}
          >
            <option value="">All categories</option>
            {route && !categories.includes(route) && (
              <option value={route}>{route} (no current entries)</option>
            )}
            {categories.map((item) => (
              <option key={item}>{item}</option>
            ))}
          </select>
        </label>
        <label className="form-field">
          Diagnostic
          <select
            value={diagnostic}
            onChange={(event) => setDiagnostic(event.target.value)}
          >
            <option value="">All entries</option>
            <option value="with">With diagnostic</option>
            <option value="without">Without diagnostic</option>
          </select>
        </label>
      </div>
      {rows.length ? (
        <DataTable
          key={route + ":" + diagnostic}
          label="StealthSurf observations"
          headers={["Time", "Route", "Engine", "Diagnostic"]}
          rows={rows.map((row, index) => ({
            key: row.atMs + "-" + index,
            cells: [
              <Timestamp value={row.atMs} />,
              row.route,
              row.engine,
              row.error ? diagnosticLabels[row.error] : "—",
            ],
          }))}
        />
      ) : (
        <EmptyState>
          {snapshot.routes.length
            ? "No entries match the filters."
            : "No entries observed."}
        </EmptyState>
      )}
    </Card>
  )
}
