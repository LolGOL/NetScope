import { useEffect, useRef, useState } from "react"
import { radarApi } from "./radar-ipc"
import {
  metric,
  parseScope,
  radarError,
  radarStatus,
  scopeDraft,
  timestamp,
  windows,
} from "./radar-model"
import type { Dashboard, RadarPreferences, RadarView } from "./radar-model"
import "./radar.css"
import { RadarQuality, RadarResults } from "./radar-results"
import { Card, EmptyState, ErrorState, StatusIndicator } from "./ui"

export function RadarDashboard({ active }: { active: boolean }) {
  const [data, setData] = useState<Dashboard>()
  const [readError, setReadError] = useState(false)
  const [actionError, setActionError] = useState("")
  const [busy, setBusy] = useState(false)
  const action = useRef(false)
  const requestVersion = useRef(0)

  useEffect(() => {
    if (!active) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout>
    async function read() {
      const version = requestVersion.current
      if (!action.current) {
        try {
          const snapshot = await radarApi.dashboard()
          if (!cancelled && version === requestVersion.current) {
            setData((previous) => {
              const prior = previous?.analytics
              if (
                prior?.data &&
                snapshot.analytics.data &&
                prior.receivedAtMs === snapshot.analytics.receivedAtMs
              ) {
                snapshot.analytics.data = prior.data
              }
              return snapshot
            })
            setReadError(false)
          }
        } catch {
          if (!cancelled && version === requestVersion.current)
            setReadError(true)
        }
      }
      if (!cancelled) timer = setTimeout(read, 1000)
    }
    void read()
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [active])

  async function run(perform: () => Promise<void>, failure: string) {
    if (action.current) return
    action.current = true
    requestVersion.current++
    setBusy(true)
    setActionError("")
    try {
      await perform()
    } catch {
      setActionError(failure)
    } finally {
      action.current = false
      setBusy(false)
    }
  }

  async function configure(preferences: RadarPreferences) {
    await run(
      async () => {
        await radarApi.configure(preferences)
        setData(await radarApi.dashboard())
      },
      preferences.enabled
        ? "Radar settings could not be applied. Check the local data directory."
        : "Radar settings could not be saved. Verify the source state before restarting NetScope.",
    )
  }

  if (!data)
    return readError ? (
      <ErrorState>Radar dashboard could not be loaded.</ErrorState>
    ) : (
      <EmptyState>Reading Radar settings…</EmptyState>
    )

  const { preferences, analytics, network } = data
  const suspended =
    analytics.status === "paused" || analytics.status === "stopped"
  const enabled = preferences.enabled
  const canRequest = active && enabled && !suspended && !busy
  const global =
    preferences.scope.kind === "summary" && preferences.scope.country === null
  const visible = network.data?.data

  return (
    <>
      {readError && (
        <ErrorState>
          Radar snapshot could not be read. The displayed copy may be stale.
        </ErrorState>
      )}
      {actionError && <ErrorState>{actionError}</ErrorState>}
      <RadarControls
        key={JSON.stringify(preferences.scope)}
        preferences={preferences}
        blocked={!active || busy}
        configure={configure}
      />
      <Card
        title="Analytics"
        aside={<RadarStatus view={analytics} pending={data.refreshPending} />}
      >
        <div className="radar-actions">
          <button
            type="button"
            disabled={
              !canRequest ||
              readError ||
              data.refreshPending ||
              analytics.refreshing ||
              (analytics.error?.kind === "http" &&
                analytics.error.status === 400)
            }
            onClick={() =>
              void run(async () => {
                if (!(await radarApi.refresh())) throw new Error()
                setData(await radarApi.dashboard())
              }, "Refresh could not be queued. Check whether Radar is enabled, paused or already loading.")
            }
          >
            Refresh analytics
          </button>
          {(data.refreshPending || analytics.refreshing) && analytics.data && (
            <span role="status">
              {analytics.refreshing ? "Refreshing…" : "Refresh queued"}
            </span>
          )}
          {enabled && !suspended && data.backoffMs !== null && (
            <span role="status">
              Request backoff · {Math.ceil(data.backoffMs / 1000)} s remaining
            </span>
          )}
        </div>
        {radarError(analytics.error, global) && (
          <ErrorState>{radarError(analytics.error, global)}</ErrorState>
        )}
        {!enabled && (
          <EmptyState>Enable Radar to load external analytics.</EmptyState>
        )}
        {enabled && !analytics.data && !analytics.error && (
          <EmptyState>No analytics snapshot for the selected scope.</EmptyState>
        )}
      </Card>
      {enabled && <RadarQuality view={analytics} scope={preferences.scope} />}
      {enabled && analytics.data && (
        <RadarResults result={analytics.data} active={active} />
      )}
      <Card
        title="Network visible to Radar"
        aside={
          enabled && (network.status !== "waiting" || data.networkPending) ? (
            <RadarStatus view={network} pending={data.networkPending} />
          ) : undefined
        }
      >
        <p className="message">
          Radar classifies the network seen by its server. A VPN exit can change
          the result. The lookup leaves analytics filters as selected.
        </p>
        <div className="radar-actions">
          <button
            type="button"
            disabled={
              !canRequest ||
              readError ||
              data.networkPending ||
              network.refreshing
            }
            onClick={() =>
              void run(async () => {
                if (!(await radarApi.network())) throw new Error()
                setData(await radarApi.dashboard())
              }, "Network lookup could not be queued. Check whether Radar is enabled, paused or already loading.")
            }
          >
            Detect network
          </button>
        </div>
        {radarError(network.error) && (
          <ErrorState>{radarError(network.error)}</ErrorState>
        )}
        {enabled && visible && (
          <dl className="radar-facts">
            <div>
              <dt>Country</dt>
              <dd>{visible.country_code ?? "—"}</dd>
            </div>
            <div>
              <dt>Region</dt>
              <dd>{visible.region_code ?? "—"}</dd>
            </div>
            <div>
              <dt>ASN</dt>
              <dd>{visible.asn ?? "—"}</dd>
            </div>
            <div>
              <dt>Network type hint</dt>
              <dd>{visible.net_type_hint ?? "—"}</dd>
            </div>
            <div>
              <dt>Data center</dt>
              <dd>
                {visible.is_datacenter == null
                  ? "—"
                  : visible.is_datacenter
                    ? "Yes"
                    : "No"}
              </dd>
            </div>
            <div>
              <dt>Received</dt>
              <dd>
                {timestamp(
                  network.receivedAtMs === null
                    ? null
                    : network.receivedAtMs / 1000,
                )}
              </dd>
            </div>
            <div>
              <dt>Snapshot age</dt>
              <dd>
                {metric(
                  network.ageMs === null
                    ? null
                    : Math.floor(network.ageMs / 1000),
                  " s",
                )}
              </dd>
            </div>
          </dl>
        )}
      </Card>
    </>
  )
}

function RadarStatus({
  view,
  pending,
}: {
  view: RadarView<unknown>
  pending: boolean
}) {
  const status = view.status
  const tone =
    status === "stale" || status === "insufficient"
      ? "warning"
      : status === "unavailable" || status === "contract_error"
        ? "error"
        : "neutral"
  return (
    <span role="status">
      <StatusIndicator tone={tone}>
        {radarStatus(view, pending)}
      </StatusIndicator>
    </span>
  )
}

function RadarControls({
  preferences,
  blocked,
  configure,
}: {
  preferences: RadarPreferences
  blocked: boolean
  configure: (preferences: RadarPreferences) => Promise<void>
}) {
  const [draft, setDraft] = useState(() => scopeDraft(preferences.scope))
  const [validation, setValidation] = useState("")
  function update(values: Partial<typeof draft>) {
    setDraft({ ...draft, ...values })
    setValidation("")
  }
  function apply(enabled: boolean) {
    try {
      const scope = parseScope(draft)
      setValidation("")
      void configure({ enabled, scope })
    } catch (error) {
      setValidation(
        error instanceof Error ? error.message : "Invalid Radar filters.",
      )
    }
  }
  return (
    <Card title="Source and filters">
      <p className="message" id="radar-privacy">
        When Radar is on, the external StealthSurf API sees your request IP
        address and selected filters. NetScope refreshes the selected scope
        periodically, including while the window is hidden.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault()
          apply(preferences.enabled)
        }}
      >
        <div className="radar-filters">
          <label className="form-field">
            Scope
            <select
              disabled={blocked}
              value={draft.kind}
              onChange={(event) =>
                update({ kind: event.currentTarget.value as typeof draft.kind })
              }
            >
              <option value="summary">Summary</option>
              <option value="region">Region</option>
              <option value="isp">ASN</option>
            </select>
          </label>
          <label className="form-field">
            Window
            <select
              disabled={blocked}
              value={draft.window}
              onChange={(event) =>
                update({
                  window: event.currentTarget.value as typeof draft.window,
                })
              }
            >
              {windows.map((value) => (
                <option key={value}>{value}</option>
              ))}
            </select>
          </label>
          {draft.kind !== "region" && (
            <label className="form-field">
              Country code
              <input
                disabled={blocked}
                value={draft.country}
                maxLength={4}
                placeholder={
                  draft.kind === "summary" ? "Global when blank" : "Optional"
                }
                onChange={(event) =>
                  update({ country: event.currentTarget.value })
                }
              />
            </label>
          )}
          {draft.kind !== "summary" && (
            <>
              <label className="form-field">
                Region code
                <input
                  disabled={blocked}
                  value={draft.region}
                  maxLength={16}
                  placeholder={
                    draft.kind === "region" ? "Required" : "Optional"
                  }
                  onChange={(event) =>
                    update({ region: event.currentTarget.value })
                  }
                />
              </label>
              <label className="form-field">
                ASN
                <input
                  disabled={blocked}
                  value={draft.asn}
                  inputMode="numeric"
                  maxLength={10}
                  placeholder={draft.kind === "isp" ? "Required" : "Optional"}
                  onChange={(event) =>
                    update({ asn: event.currentTarget.value })
                  }
                />
              </label>
            </>
          )}
          {draft.kind === "region" && (
            <label className="form-field">
              Network type
              <select
                disabled={blocked}
                value={draft.netType}
                onChange={(event) =>
                  update({
                    netType: event.currentTarget.value as typeof draft.netType,
                  })
                }
              >
                <option value="all">All</option>
                <option value="fixed">Fixed</option>
                <option value="mobile">Mobile</option>
              </select>
            </label>
          )}
        </div>
        {validation && <ErrorState>{validation}</ErrorState>}
        <div className="radar-actions">
          <button
            type="button"
            disabled={blocked}
            aria-describedby="radar-privacy"
            onClick={() =>
              preferences.enabled
                ? void configure({ ...preferences, enabled: false })
                : apply(true)
            }
          >
            {preferences.enabled ? "Disable Radar" : "Enable Radar"}
          </button>
          <button type="submit" disabled={blocked}>
            {preferences.enabled ? "Apply filters" : "Save filters"}
          </button>
        </div>
      </form>
    </Card>
  )
}
