import { useContext, useEffect, useState } from "react"
import { getNetworkSnapshot } from "./ipc"
import type { NetworkSnapshot, Source, TrafficDirection } from "./ipc"

export function useNetworkSnapshot(enabled: boolean) {
  return useLocalSnapshot(getNetworkSnapshot, enabled)
}

export function useLocalSnapshot<T>(read: () => Promise<T>, enabled: boolean) {
  const [snapshot, setSnapshot] = useState<T | null>(null)
  const [ipcError, setIpcError] = useState(false)

  useEffect(() => {
    if (!enabled) return
    let active = true
    let timeout: number | undefined
    async function refresh() {
      try {
        const response = await read()
        if (active) {
          setSnapshot(response)
          setIpcError(false)
        }
      } catch {
        if (active) {
          setSnapshot(null)
          setIpcError(true)
        }
      } finally {
        if (active) timeout = window.setTimeout(refresh, 1000)
      }
    }
    void refresh()
    return () => {
      active = false
      window.clearTimeout(timeout)
    }
  }, [read, enabled])

  return { snapshot, ipcError }
}

import { TrafficChart } from "./traffic-chart"
import { formatRate, observedInterface, orderInterfaces } from "./presentation"
import { strings } from "./strings"
import {
  Card,
  DataTable,
  EmptyState,
  ErrorState,
  ExpandableSection,
  MetricCard,
  PreferencesContext,
  StatusIndicator,
  Tooltip,
} from "./ui"

export function NetworkView({
  section,
  snapshot,
  ipcError,
  selected,
  select,
}: {
  section: "Overview" | "Interfaces" | "Routes" | "DNS"
  snapshot: NetworkSnapshot | null
  ipcError: boolean
  selected: string | null
  select: (id: string | null) => void
}) {
  if (!snapshot)
    return (
      <div className="panel">
        {ipcError ? (
          <ErrorState>
            Could not read the network snapshot. Retrying…
          </ErrorState>
        ) : (
          <p className="message" role="status">
            Waiting for the network collector…
          </p>
        )}
      </div>
    )
  if (section === "Overview")
    return <Overview snapshot={snapshot} selected={selected} select={select} />
  if (section === "Interfaces") return <Interfaces snapshot={snapshot} />
  if (section === "Routes") return <Routes snapshot={snapshot} />
  return <Dns snapshot={snapshot} />
}

export function Timestamp({ value }: { value: number | null }) {
  if (value === null) return "N/A"
  const time = new Date(value)
  return <time dateTime={time.toISOString()}>{time.toLocaleTimeString()}</time>
}

function SourceState({ source }: { source: Source<unknown> }) {
  const state = source.stale
    ? "Stale"
    : source.error
      ? "Unavailable"
      : source.data === null
        ? "Waiting for sample"
        : "Current"
  return (
    <StatusIndicator
      tone={
        source.stale
          ? "warning"
          : source.error
            ? "error"
            : source.data === null
              ? "neutral"
              : "good"
      }
    >
      {state}
      {source.lastSuccessAtMs !== null && (
        <>
          {" "}
          · <Timestamp value={source.lastSuccessAtMs} />
        </>
      )}
    </StatusIndicator>
  )
}

function SourceDetails({ source }: { source: Source<unknown> }) {
  if (!source.error && !source.stale) return null
  return (
    <p className="source-notice">
      {source.stale ? strings.stale : "Windows could not read this source."}
      {source.error && (
        <>
          {" "}
          {source.error.operation}
          {source.error.code === null ? "" : ` (${source.error.code})`}.
        </>
      )}
    </p>
  )
}

const kinds = {
  hardware: "Physical",
  software: "Loopback or tunnel",
  non_hardware: "Other software",
} as const

function linkSpeed(value: string | null | undefined) {
  if (value == null) return strings.unavailable
  const speed = Number(value)
  if (speed >= 1e9) return `${(speed / 1e9).toLocaleString()} Gbps`
  if (speed >= 1e6) return `${(speed / 1e6).toLocaleString()} Mbps`
  return `${speed.toLocaleString()} bit/s`
}

function interfaceState(value: string) {
  return value === "up" ? "Link up" : value.replaceAll("_", " ")
}

function Overview({
  snapshot,
  selected,
  select,
}: {
  snapshot: NetworkSnapshot
  selected: string | null
  select: (id: string | null) => void
}) {
  const { units } = useContext(PreferencesContext)
  const items = orderInterfaces(snapshot.interfaces.data ?? [])
  const current = observedInterface(items, selected)
  const id = current?.id
  const latest = snapshot.history.at(-1)
  const rates =
    !snapshot.interfaces.stale && !snapshot.interfaces.error && id
      ? latest?.rates[id]
      : undefined
  return (
    <Card
      title="Interface traffic"
      aside={<SourceState source={snapshot.interfaces} />}
    >
      <div className="overview-controls">
        <label className="form-field" htmlFor="interface-picker">
          Observed interface
          <select
            id="interface-picker"
            title={current?.name || undefined}
            value={selected ?? ""}
            onChange={(event) => select(event.target.value || null)}
            disabled={!items.length && selected === null}
          >
            <option value="">
              Automatic
              {current && selected === null
                ? ` · ${current.name || current.index}`
                : ""}
            </option>
            {selected !== null && !current && (
              <option value={selected}>Selected interface unavailable</option>
            )}
            {(Object.keys(kinds) as (keyof typeof kinds)[]).map((kind) => {
              const group = items.filter((item) => item.kind === kind)
              return group.length ? (
                <optgroup key={kind} label={kinds[kind]}>
                  {group.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name || `Interface ${item.index}`}
                    </option>
                  ))}
                </optgroup>
              ) : null
            })}
          </select>
        </label>
        <div className="link-summary">
          <StatusIndicator
            tone={
              current?.status === "up" && !snapshot.interfaces.stale
                ? "good"
                : "neutral"
            }
          >
            {current
              ? `${interfaceState(current.status)}${snapshot.interfaces.stale ? " (last observed)" : ""}`
              : "Interface unavailable"}
          </StatusIndicator>
          {current && (
            <span>
              <Tooltip label="Link speed">{strings.linkSpeed}</Tooltip> ·{" "}
              {linkSpeed(current.receiveLinkBps)} ↓ /{" "}
              {linkSpeed(current.transmitLinkBps)} ↑
            </span>
          )}
        </div>
      </div>
      <SourceDetails source={snapshot.interfaces} />
      <dl className="traffic-metrics">
        <MetricCard label="Download" tone="receive">
          {formatRate(rates?.receiveBytesPerSecond, units)}
        </MetricCard>
        <MetricCard label="Upload" tone="transmit">
          {formatRate(rates?.transmitBytesPerSecond, units)}
        </MetricCard>
      </dl>
      <TrafficChart
        samples={snapshot.history}
        now={snapshot.monotonicMs}
        id={id}
      />
    </Card>
  )
}

export function NetworkSources({
  snapshot,
}: {
  snapshot: NetworkSnapshot | null
}) {
  if (!snapshot) return null
  return (
    <Card title="Windows data sources">
      <dl className="details">
        <div className="detail">
          <dt>Interfaces</dt>
          <dd>
            <SourceState source={snapshot.interfaces} />
          </dd>
        </div>
        <div className="detail">
          <dt>Addressing and DNS</dt>
          <dd>
            <SourceState source={snapshot.adapters} />
          </dd>
        </div>
        <div className="detail">
          <dt>Routes</dt>
          <dd>
            <SourceState source={snapshot.routes} />
          </dd>
        </div>
        <div className="detail">
          <dt>Internet reachability</dt>
          <dd>Unverified · passive monitoring</dd>
        </div>
      </dl>
    </Card>
  )
}
export function NetworkDiagnostics({
  snapshot,
}: {
  snapshot: NetworkSnapshot | null
}) {
  const duration = (value: number | null | undefined) =>
    value == null ? "N/A" : `${value.toFixed(3)} ms`
  return (
    <section
      className="panel network-diagnostics"
      aria-labelledby="collection-title"
    >
      <div className="panel-header">
        <h2 id="collection-title">Network collection</h2>
      </div>
      <dl className="details">
        <div className="detail">
          <dt>Interface poll</dt>
          <dd>{duration(snapshot?.interfaces.pollDurationMs)}</dd>
        </div>
        <div className="detail">
          <dt>IP and DNS poll</dt>
          <dd>{duration(snapshot?.adapters.pollDurationMs)}</dd>
        </div>
        <div className="detail">
          <dt>Route poll</dt>
          <dd>{duration(snapshot?.routes.pollDurationMs)}</dd>
        </div>
        <div className="detail">
          <dt>Sample interval</dt>
          <dd>{duration(snapshot?.history.at(-1)?.intervalMs)}</dd>
        </div>
      </dl>
    </section>
  )
}

function formatCounter(value: string) {
  return BigInt(value).toLocaleString()
}

function directionLabel(direction: TrafficDirection) {
  return [
    `${formatCounter(direction.bytes)} B`,
    `${formatCounter(direction.unicastPackets)} unicast packets`,
    `${formatCounter(direction.nonUnicastPackets)} non-unicast packets`,
    `${formatCounter(direction.errors)} errors`,
    `${formatCounter(direction.discards)} discarded`,
  ].join(" · ")
}

function Interfaces({ snapshot }: { snapshot: NetworkSnapshot }) {
  const { units } = useContext(PreferencesContext)
  const [query, setQuery] = useState("")
  const [state, setState] = useState("all")
  const items = orderInterfaces(snapshot.interfaces.data ?? [])
  const search = query.trim().toLocaleLowerCase()
  const visible = items.filter(
    (item) =>
      (state === "all" ||
        (state === "up" ? item.status === "up" : item.status !== "up")) &&
      `${item.name} ${item.description}`.toLocaleLowerCase().includes(search),
  )
  const addresses = new Map(
    snapshot.adapters.data?.map((adapter) => [adapter.luid, adapter.addresses]),
  )
  const fresh = !snapshot.interfaces.stale && !snapshot.interfaces.error
  const latest = snapshot.history.at(-1)
  return (
    <Card
      title="Windows interfaces"
      aside={<SourceState source={snapshot.interfaces} />}
    >
      <SourceDetails source={snapshot.interfaces} />
      <div className="filters">
        <label className="form-field">
          Search interfaces
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <label className="form-field">
          State
          <select
            value={state}
            onChange={(event) => setState(event.target.value)}
          >
            <option value="all">All states</option>
            <option value="up">Link up</option>
            <option value="inactive">Inactive or unavailable</option>
          </select>
        </label>
      </div>
      {!visible.length ? (
        <EmptyState>
          {items.length
            ? "No interfaces match the filters."
            : "No interfaces available."}
        </EmptyState>
      ) : (
        visible.map((item) => {
          const ip = addresses.get(item.luid)
          const rate = fresh ? latest?.rates[item.id] : undefined
          return (
            <ExpandableSection
              key={item.id}
              label={
                <span className="interface-summary">
                  <strong>{item.name || `Interface ${item.index}`}</strong>
                  <span>{kinds[item.kind]}</span>
                  <StatusIndicator
                    tone={fresh && item.status === "up" ? "good" : "neutral"}
                  >
                    {interfaceState(item.status)}
                  </StatusIndicator>
                  <span className="interface-metrics">
                    <span aria-label="Download">
                      ↓ {formatRate(rate?.receiveBytesPerSecond, units)}
                    </span>
                    <span aria-label="Upload">
                      ↑ {formatRate(rate?.transmitBytesPerSecond, units)}
                    </span>
                  </span>
                  <span>
                    {item.receiveLinkBps === null
                      ? "Link speed unavailable"
                      : `Link ${linkSpeed(item.receiveLinkBps)}`}
                  </span>
                </span>
              }
            >
              <p className="source-notice">{item.description}</p>
              <dl className="details">
                <div className="detail">
                  <dt>Identifier</dt>
                  <dd>{item.id}</dd>
                </div>
                <div className="detail">
                  <dt>LUID</dt>
                  <dd>{item.luid}</dd>
                </div>
                <div className="detail">
                  <dt>
                    <Tooltip label="Windows interface index">
                      {strings.index}
                    </Tooltip>{" "}
                    / type
                  </dt>
                  <dd>
                    {item.index} / {item.interfaceType}
                  </dd>
                </div>
                <div className="detail">
                  <dt>
                    <Tooltip label="MTU">{strings.mtu}</Tooltip>
                  </dt>
                  <dd>{item.mtu === null ? "N/A" : `${item.mtu} B`}</dd>
                </div>
                <div className="detail">
                  <dt>Receive link speed</dt>
                  <dd>{linkSpeed(item.receiveLinkBps)}</dd>
                </div>
                <div className="detail">
                  <dt>Transmit link speed</dt>
                  <dd>{linkSpeed(item.transmitLinkBps)}</dd>
                </div>
                <div className="detail wide-detail">
                  <dt>
                    IP addresses · <SourceState source={snapshot.adapters} />
                  </dt>
                  <dd>
                    {ip?.join(", ") ||
                      (ip ? "None reported" : strings.unavailable)}
                  </dd>
                </div>
                <div className="detail wide-detail">
                  <dt>
                    Receive counters ·{" "}
                    <Tooltip label="Packet discards">
                      {strings.discards}
                    </Tooltip>
                  </dt>
                  <dd>{directionLabel(item.receive)}</dd>
                </div>
                <div className="detail wide-detail">
                  <dt>Transmit counters</dt>
                  <dd>{directionLabel(item.transmit)}</dd>
                </div>
              </dl>
            </ExpandableSection>
          )
        })
      )}
    </Card>
  )
}

function Routes({ snapshot }: { snapshot: NetworkSnapshot }) {
  const [family, setFamily] = useState("all")
  const [query, setQuery] = useState("")
  const names = new Map(
    snapshot.interfaces.data?.map((item) => [item.luid, item.name]),
  )
  const search = query.trim().toLocaleLowerCase()
  const routes = (snapshot.routes.data ?? []).filter(
    (row) =>
      (family === "all" || row.family === family) &&
      `${row.destination}/${row.prefixLength} ${row.nextHop ?? "on-link"} ${names.get(row.interfaceLuid) || row.interfaceIndex}`
        .toLocaleLowerCase()
        .includes(search),
  )
  return (
    <Card
      title="System routing table"
      aside={<SourceState source={snapshot.routes} />}
    >
      <p className="source-notice">
        Windows reports configured routes. The path of a specific connection
        remains unverified.
      </p>
      <SourceDetails source={snapshot.routes} />
      <div className="filters">
        <label className="form-field">
          Search routes
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <label className="form-field">
          Address family
          <select
            value={family}
            onChange={(event) => setFamily(event.target.value)}
          >
            <option value="all">IPv4 and IPv6</option>
            <option>IPv4</option>
            <option>IPv6</option>
          </select>
        </label>
      </div>
      {routes.length ? (
        <DataTable
          key={family + ":" + search}
          label="Windows routes"
          headers={[
            "Family",
            "Destination prefix",
            "Next hop",
            "Interface",
            <Tooltip label="Route metric">{strings.routeMetric}</Tooltip>,
            "Interface metric",
          ]}
          rows={routes.map((row, index) => ({
            key: `${row.family}/${row.destination}/${row.interfaceLuid}/${index}`,
            cells: [
              row.family,
              `${row.destination}/${row.prefixLength}${row.isDefault ? " (default)" : ""}`,
              row.nextHop ?? "On-link",
              names.get(row.interfaceLuid) || row.interfaceIndex,
              row.routeMetric,
              row.interfaceMetric,
            ],
          }))}
        />
      ) : (
        <EmptyState>
          {snapshot.routes.data?.length
            ? "No routes match the filters."
            : "No routes available."}
        </EmptyState>
      )}
    </Card>
  )
}

function Dns({ snapshot }: { snapshot: NetworkSnapshot }) {
  const adapters = snapshot.adapters.data ?? []
  const active = (item: (typeof adapters)[number]) =>
    item.status === "up" && item.dnsServers.length > 0
  const rows = (group: typeof adapters) =>
    group.map((item) => ({
      key: item.luid,
      cells: [
        item.name || "Unnamed",
        interfaceState(item.status),
        item.dnsServers.join(", ") || "None configured",
      ],
    }))
  const headers = ["Interface", "State", "DNS servers"]
  return (
    <Card
      title="Configured DNS servers"
      aside={<SourceState source={snapshot.adapters} />}
    >
      <p className="source-notice">
        Windows reports settings per interface. The resolver used by an
        individual query remains unverified.
      </p>
      <SourceDetails source={snapshot.adapters} />
      {adapters.some(active) ? (
        <DataTable
          label="Active interfaces with DNS"
          headers={headers}
          rows={rows(adapters.filter(active))}
        />
      ) : (
        <EmptyState>
          No active interfaces with configured DNS were reported.
        </EmptyState>
      )}
      {adapters.some((item) => !active(item)) && (
        <ExpandableSection label="Other interfaces">
          <DataTable
            label="Other interfaces"
            headers={headers}
            rows={rows(adapters.filter((item) => !active(item)))}
          />
        </ExpandableSection>
      )}
    </Card>
  )
}
