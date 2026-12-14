import {
  Card,
  DataTable,
  EmptyState,
  ExpandableSection,
  PreferencesContext,
  StatusIndicator,
  Tooltip,
} from "./ui"
import { strings } from "./strings"
import { formatRate } from "./presentation"
import { useContext, useEffect, useMemo, useState } from "react"
import { incidentApi } from "./ipc"
import { IncidentRadar } from "./incident-radar"
import type { IncidentDetail, IncidentFormat, IncidentRow } from "./ipc"
import { Timestamp, useLocalSnapshot } from "./network"

const BEFORE_MS = 60_000
const AFTER_MS = 30_000
const formats: IncidentFormat[] = ["json", "markdown", "csv"]

const coverageLabels: Record<string, string> = {
  short_history: "Less than 60 seconds of continuous history were available.",
  monitoring_gap: "The requested history window includes a monitoring gap.",
  system_sleep: "Windows sleep interrupted the capture.",
  history_limit: "The rolling buffer reached a limit.",
  stopped_early: "The capture was stopped early.",
  completion_delayed: "The backend finalized the capture after its deadline.",
  capture_limit: "The capture reached a limit and dropped records.",
  no_telemetry: "The capture has no telemetry.",
}

function label(value: string) {
  const text = value.replaceAll("_", " ")
  return text.charAt(0).toUpperCase() + text.slice(1)
}

function seconds(ms: number) {
  return `${(ms / 1000).toFixed(1)} s`
}

function errorMessage(error: unknown) {
  return typeof error === "string" ? error : "The incident request failed."
}

export function useIncidentStatus(enabled: boolean) {
  return useLocalSnapshot(incidentApi.status, enabled)
}

type StatusProps = ReturnType<typeof useIncidentStatus>

export function CaptureShortcut({
  snapshot,
  ipcError,
  open,
  paused,
}: StatusProps & { open: () => void; paused: boolean }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  return (
    <Card
      title="Incident recorder"
      aside={
        <StatusIndicator
          tone={
            ipcError ? "error" : snapshot?.phase === "idle" ? "good" : "neutral"
          }
        >
          {ipcError
            ? "Unavailable"
            : paused
              ? "Paused"
              : snapshot?.phase === "capturing"
                ? "Recording"
                : snapshot
                  ? "Ready"
                  : "Waiting"}
        </StatusIndicator>
      }
    >
      <p className="source-notice">
        {snapshot
          ? `Rolling buffer · ${seconds(snapshot.historyMs)} of 60 s available`
          : "Waiting for the initial recorder status."}
      </p>
      <div className="card-content incident-actions">
        <button
          className="primary"
          type="button"
          disabled={!snapshot || busy || ipcError || paused}
          onClick={async () => {
            if (snapshot?.phase === "capturing") {
              open()
              return
            }
            setBusy(true)
            setError("")
            try {
              await incidentApi.start("", "", null)
              open()
            } catch (error) {
              setError(errorMessage(error))
            } finally {
              setBusy(false)
            }
          }}
        >
          {snapshot?.phase === "capturing"
            ? "View capture"
            : "Capture Incident"}
        </button>
        {error && <span role="alert">{error}</span>}
      </div>
    </Card>
  )
}

export function IncidentsView({
  snapshot,
  ipcError,
  paused,
}: StatusProps & { paused: boolean }) {
  const [title, setTitle] = useState("")
  const [description, setDescription] = useState("")
  const [interfaceId, setInterfaceId] = useState("")
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState("")
  const [error, setError] = useState("")
  const [saved, setSaved] = useState<Awaited<
    ReturnType<typeof incidentApi.list>
  > | null>(null)
  const [detail, setDetail] = useState<IncidentDetail | null>(null)
  const [following, setFollowing] = useState<string | null>(null)
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null)

  useEffect(() => {
    let active = true
    incidentApi.list().then(
      (listing) => {
        if (active) setSaved(listing)
      },
      (error) => {
        if (active) setError(errorMessage(error))
      },
    )
    return () => {
      active = false
    }
  }, [])

  const finished = snapshot?.recent[0]?.id === following ? following : null
  useEffect(() => {
    if (!finished) return
    let active = true
    incidentApi.read(finished).then(
      (incident) => {
        if (active) setDetail(incident)
      },
      (error) => {
        if (active) setError(errorMessage(error))
      },
    )
    return () => {
      active = false
    }
  }, [finished])

  async function act(action: () => Promise<void>) {
    setBusy(true)
    setError("")
    setMessage("")
    try {
      await action()
    } catch (error) {
      setError(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  const capturing = snapshot?.phase === "capturing"
  const interfaceIds = snapshot?.interfaceIds ?? []
  const chosen = interfaceIds.some((id) => String(id) === interfaceId)
    ? interfaceId
    : ""
  const choiceMissing = interfaceId !== "" && chosen === ""
  const savedIds = new Set(saved?.incidents.map((incident) => incident.id))
  const recent = snapshot?.recent ?? []
  const incidents = [
    ...recent,
    ...(saved?.incidents ?? []).filter(
      ({ id }) => !recent.some((item) => item.id === id),
    ),
  ]

  return (
    <>
      <section className="panel network-panel">
        <div className="panel-header">
          <h2>Capture</h2>
          <span role="status">
            {capturing
              ? "Recording"
              : snapshot
                ? "Ready to capture"
                : "Waiting for backend"}
          </span>
        </div>
        <p className="message">
          {snapshot
            ? `History ${seconds(snapshot.historyMs)} / 60 s · ${snapshot.bufferRows} records · ${(snapshot.bufferBytes / 1024).toFixed(1)} KiB of JSON${snapshot.bufferLimited ? " · buffer limit reached" : ""}`
            : "Waiting for history."}
        </p>
        {ipcError && <p role="alert">Incident status is unavailable.</p>}
        <CaptureWindow
          before={snapshot?.historyMs ?? 0}
          after={capturing ? AFTER_MS - snapshot.remainingMs : 0}
        />
        <form
          className="incident-form"
          onSubmit={(event) => {
            event.preventDefault()
            void act(async () => {
              setFollowing(
                await incidentApi.start(
                  title,
                  description,
                  chosen ? Number(chosen) : null,
                ),
              )
              setTitle("")
              setDescription("")
            })
          }}
        >
          <label>
            Title{" "}
            <input
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              maxLength={100}
            />
          </label>
          <label>
            Description (optional){" "}
            <textarea
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              maxLength={1000}
              rows={2}
            />
          </label>
          <label className="incident-interface-field">
            Interface for rate comparison
            <select
              value={interfaceId}
              onChange={(event) => setInterfaceId(event.target.value)}
            >
              <option value="">Auto · active physical</option>
              {choiceMissing && (
                <option value={interfaceId}>
                  IF {interfaceId} · unavailable
                </option>
              )}
              {interfaceIds.map((id) => (
                <option key={id} value={id}>
                  IF {id}
                </option>
              ))}
            </select>
          </label>
          <p className="message">
            Title and description stay in this session. Saved and exported
            reports omit both fields.
          </p>
          {!capturing && (
            <button
              className="secondary"
              type="submit"
              disabled={!snapshot || busy || choiceMissing || paused}
            >
              Capture Incident
            </button>
          )}
        </form>
        {capturing && (
          <div className="incident-actions card-content">
            <progress
              aria-label="Post-marker capture"
              max={AFTER_MS}
              value={AFTER_MS - snapshot.remainingMs}
            />
            <span>{seconds(snapshot.remainingMs)} remaining</span>
            <button
              className="secondary"
              type="button"
              disabled={busy}
              onClick={() => void act(incidentApi.stop)}
            >
              Finish early
            </button>
          </div>
        )}
      </section>

      <section className="panel network-panel">
        <div className="panel-header">
          <h2>Recorded incidents</h2>
        </div>
        <p className="message">
          Up to four recent captures stay in memory. Save an incident to keep it
          after closing NetScope.
        </p>
        {incidents.length === 0 && <p>No recorded incidents.</p>}
        <ul className="incident-list">
          {incidents.map((item) => (
            <li key={item.id} className="incident-actions">
              <button
                className="secondary"
                type="button"
                disabled={busy}
                onClick={() =>
                  void act(async () => {
                    setFollowing(null)
                    setDetail(await incidentApi.read(item.id))
                  })
                }
              >
                {item.title}
              </button>
              <Timestamp value={item.marker.observedAtMs} />
              <span>
                {captureLabel(item.phase)}
                {savedIds.has(item.id) ? " · Saved" : ""}
              </span>
              {savedIds.has(item.id) && (
                <button
                  className="secondary"
                  type="button"
                  disabled={busy}
                  onClick={() => setConfirmDelete(item.id)}
                >
                  Delete saved copy
                </button>
              )}
            </li>
          ))}
          {saved?.invalid.map((id) => (
            <li key={id} className="incident-actions">
              <span>Damaged incident {id}</span>
              <button
                className="secondary"
                type="button"
                disabled={busy}
                onClick={() => setConfirmDelete(id)}
              >
                Delete damaged file
              </button>
            </li>
          ))}
        </ul>
        {confirmDelete && (
          <div
            className="incident-actions"
            role="group"
            aria-label="Confirm deletion"
          >
            <span>Permanently delete the selected saved file?</span>
            <button
              className="secondary"
              type="button"
              disabled={busy}
              onClick={() =>
                void act(async () => {
                  await incidentApi.remove(confirmDelete)
                  setConfirmDelete(null)
                  if (
                    detail?.id === confirmDelete &&
                    !recent.some((item) => item.id === confirmDelete)
                  )
                    setDetail(null)
                  setSaved(await incidentApi.list())
                  setMessage("Saved file deleted.")
                })
              }
            >
              Confirm deletion
            </button>
            <button
              className="secondary"
              type="button"
              disabled={busy}
              onClick={() => setConfirmDelete(null)}
            >
              Cancel
            </button>
          </div>
        )}
      </section>
      {error && (
        <p className="panel message" role="alert">
          {error}
        </p>
      )}
      {message && (
        <p className="panel message incident-result" role="status">
          {message}
        </p>
      )}
      {detail && (
        <IncidentReport key={detail.id} incident={detail}>
          {detail.phase !== "failed" && (
            <div className="incident-actions">
              <button
                className="secondary"
                type="button"
                disabled={busy || savedIds.has(detail.id)}
                onClick={() =>
                  void act(async () => {
                    await incidentApi.save(detail.id)
                    setSaved(await incidentApi.list())
                    setMessage("Incident saved locally.")
                  })
                }
              >
                Save incident
              </button>
              {formats.map((format) => (
                <button
                  key={format}
                  className="secondary"
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void act(async () => {
                      const result = await incidentApi.export(detail.id, format)
                      setMessage(
                        `Exported ${result.bytes.toLocaleString()} bytes to ${result.path}`,
                      )
                    })
                  }
                >
                  Export{" "}
                  {format === "markdown" ? "Markdown" : format.toUpperCase()}
                </button>
              ))}
            </div>
          )}
        </IncidentReport>
      )}
    </>
  )
}

function IncidentReport({
  incident,
  children,
}: {
  incident: IncidentDetail
  children: React.ReactNode
}) {
  const { units } = useContext(PreferencesContext)
  const technicalEvidence = incident.observations.filter(
    ({ detail }) => detail != null,
  )
  const sourceLimits = incident.incomplete.filter(
    (reason) => reason.startsWith("coverage_") || reason === "no_telemetry",
  )
  const windowLimits = incident.incomplete.filter(
    (reason) => !sourceLimits.includes(reason),
  )
  const interrupted = incident.incomplete.includes("system_sleep")
  const stopped = incident.incomplete.includes("stopped_early")

  return (
    <section className="panel network-panel">
      <div className="panel-header">
        <h2>{incident.title}</h2>
        <StatusIndicator
          tone={
            incident.phase === "failed"
              ? "error"
              : interrupted || stopped
                ? "warning"
                : "neutral"
          }
        >
          {interrupted
            ? "Capture interrupted by Windows sleep"
            : stopped
              ? "Capture stopped early"
              : incident.followupMs >= AFTER_MS
                ? "Capture completed"
                : captureLabel(incident.phase)}
        </StatusIndicator>
      </div>
      {incident.description && (
        <p className="incident-result source-notice">{incident.description}</p>
      )}
      <p className="incident-actions">
        <Timestamp value={incident.marker.observedAtMs} />
        <span>
          {seconds(incident.historyMs)} before · {seconds(incident.followupMs)}{" "}
          after
        </span>
      </p>
      <CaptureWindow before={incident.historyMs} after={incident.followupMs} />
      {children}
      {incident.externalRadarContext?.status === "cached" && (
        <p className="source-notice">
          Exports omit Radar country, region and ASN. Aggregates and times may
          still identify a network.
        </p>
      )}
      <h3>Observations</h3>
      {incident.observations.length === 0 && (
        <p>No supported observation was derived from the captured evidence.</p>
      )}
      <ul>
        {incident.observations.map((item, index) => (
          <li key={index}>
            {label(item.category)} ({item.count}) · records{" "}
            {item.evidence
              .slice(0, 12)
              .map((id) => `#${id}`)
              .join(", ")}
            {item.evidence.length > 12 ? "…" : ""}
            {item.category === "interface_rate_decreased" &&
              item.detail !== null &&
              typeof item.detail === "object" &&
              "beforeBytesPerSecond" in item.detail &&
              "afterBytesPerSecond" in item.detail &&
              typeof item.detail.beforeBytesPerSecond === "number" &&
              typeof item.detail.afterBytesPerSecond === "number" && (
                <span>
                  {" "}
                  ·{" "}
                  {"direction" in item.detail &&
                  item.detail.direction === "transmit"
                    ? "Upload"
                    : "Download"}{" "}
                  {formatRate(item.detail.beforeBytesPerSecond, units)} →{" "}
                  {formatRate(item.detail.afterBytesPerSecond, units)}
                </span>
              )}
          </li>
        ))}
      </ul>
      <h3>Local sources at end</h3>
      <dl className="details">
        {Object.entries(incident.sources).map(([source, state]) => (
          <div className="detail" key={source}>
            <dt>{label(source)}</dt>
            <dd>{label(state)}</dd>
          </div>
        ))}
      </dl>
      {sourceLimits.length > 0 && (
        <>
          <h3>
            <Tooltip label="Limited source coverage">
              {strings.coverage}
            </Tooltip>
          </h3>
          <ul>
            {sourceLimits.map((reason) => (
              <li key={reason}>
                {coverageLabels[reason] ??
                  label(reason.replace(/^coverage_/, ""))}
              </li>
            ))}
          </ul>
        </>
      )}
      {windowLimits.length > 0 && (
        <>
          <h3>Capture window limits</h3>
          <ul>
            {windowLimits.map((reason) => (
              <li key={reason}>{coverageLabels[reason] ?? label(reason)}</li>
            ))}
          </ul>
        </>
      )}
      {technicalEvidence.length > 0 && (
        <ExpandableSection label="Technical evidence">
          <ul className="evidence-list">
            {technicalEvidence.map((item, index) => (
              <li key={index} className="incident-result">
                {label(item.category)} · {JSON.stringify(item.detail)}
              </li>
            ))}
          </ul>
        </ExpandableSection>
      )}
      <IncidentRadar context={incident.externalRadarContext} />
      <IncidentTimeline key={incident.id} incident={incident} />
    </section>
  )
}

function captureLabel(phase: IncidentDetail["phase"]) {
  const labels = {
    idle: "Rolling buffer ready",
    capturing: "Recording",
    completed: "Capture completed",
    partial: "Partial record",
    failed: "Capture failed",
  }
  return labels[phase]
}

function CaptureWindow({ before, after }: { before: number; after: number }) {
  return (
    <figure className="capture-window">
      <figcaption>Capture window</figcaption>
      <div className="capture-track">
        <progress
          aria-label="History before the mark"
          max={BEFORE_MS}
          value={Math.min(before, BEFORE_MS)}
        />
        <progress
          aria-label="Observed time after the mark"
          max={AFTER_MS}
          value={Math.min(after, AFTER_MS)}
        />
      </div>
      <div className="capture-ticks">
        <span>−60 s</span>
        <span>Mark</span>
        <span>+30 s</span>
      </div>
      <p>
        {seconds(before)} available before · {seconds(after)} observed after
      </p>
    </figure>
  )
}

const timelineHeaders = [
  "Record",
  "Offset",
  "Observed",
  "Source time",
  "Source",
  "Category",
  "Details",
]
function timelineRows(rows: IncidentRow[], marker: number) {
  return rows.map((row) => ({
    key: String(row.id),
    cells: [
      `#${row.id}`,
      seconds(row.time.monotonicMs - marker),
      <Timestamp value={row.time.observedAtMs} />,
      row.sourceAtMs === null ? (
        "Not supplied"
      ) : (
        <Timestamp value={row.sourceAtMs} />
      ),
      label(row.source),
      label(row.category),
      <span className="incident-result">
        {row.data == null ? "—" : JSON.stringify(row.data)}
      </span>,
    ],
  }))
}

function IncidentTimeline({ incident }: { incident: IncidentDetail }) {
  const [source, setSource] = useState("")
  const [category, setCategory] = useState("")
  const timeline = incident.rows
  const sources = useMemo(
    () => [...new Set(timeline.map((row) => row.source))].sort(),
    [timeline],
  )
  const categories = useMemo(
    () => [...new Set(timeline.map((row) => row.category))].sort(),
    [timeline],
  )
  const filtered = useMemo(
    () =>
      timeline.filter(
        (row) =>
          (!source || row.source === source) &&
          (category
            ? row.category === category
            : !["interface_measurement", "vpn_counters"].includes(
                row.category,
              )),
      ),
    [timeline, source, category],
  )

  return (
    <>
      <h3>Timeline</h3>
      <div className="filters">
        <label className="form-field">
          Source
          <select
            value={source}
            onChange={(event) => setSource(event.target.value)}
          >
            <option value="">All sources</option>
            {sources.map((item) => (
              <option key={item} value={item}>
                {label(item)}
              </option>
            ))}
          </select>
        </label>
        <label className="form-field">
          Category
          <select
            value={category}
            onChange={(event) => setCategory(event.target.value)}
          >
            <option value="">Events and snapshots</option>
            {categories.map((item) => (
              <option key={item} value={item}>
                {label(item)}
              </option>
            ))}
          </select>
        </label>
      </div>
      {filtered.length ? (
        <DataTable
          key={source + ":" + category}
          label="Capture timeline"
          headers={timelineHeaders}
          rows={timelineRows(filtered, incident.marker.monotonicMs)}
        />
      ) : (
        <EmptyState>No observations match the selected filters.</EmptyState>
      )}
      {incident.baseline.length > 0 && (
        <ExpandableSection
          label={`Initial source context (${incident.baseline.length})`}
        >
          <p className="source-notice">
            These observations establish the starting state and may predate the
            capture window.
          </p>
          <DataTable
            label="Initial source context"
            headers={timelineHeaders}
            rows={timelineRows(incident.baseline, incident.marker.monotonicMs)}
          />
        </ExpandableSection>
      )}
    </>
  )
}
