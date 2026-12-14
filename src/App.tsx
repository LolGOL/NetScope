import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { getCurrentWindow } from "@tauri-apps/api/window"
import { DesktopSettings, useDesktopLifecycle } from "./desktop"
import { getAppInfo } from "./ipc"
import type { AppInfo } from "./ipc"
import { CaptureShortcut, IncidentsView, useIncidentStatus } from "./incidents"
import {
  NetworkDiagnostics,
  NetworkSources,
  NetworkView,
  useNetworkSnapshot,
} from "./network"
import { VpnOverview, VpnView, VpnConnections, useVpnSnapshot } from "./vpn"
import { RadarDashboard } from "./radar"
import { defaults, parsePreferences, preferencesKey } from "./presentation"
import type { Preferences } from "./presentation"
import { navigation, strings } from "./strings"
import type { Section } from "./strings"
import {
  Card,
  EmptyState,
  ErrorState,
  Icon,
  NavigationItem,
  PageHeader,
  PreferencesContext,
  WindowActiveContext,
} from "./ui"

const sections = (Object.keys(navigation) as Section[]).filter(
  (name) => name !== "Settings",
)

function ApplicationDetails() {
  const [info, setInfo] = useState<AppInfo>()
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let active = true
    getAppInfo().then(
      (result) => {
        if (active) setInfo(result)
      },
      () => {
        if (active) setFailed(true)
      },
    )
    return () => {
      active = false
    }
  }, [attempt])

  return (
    <Card title="About NetScope">
      {info ? (
        <dl className="details">
          <div className="detail">
            <dt>Version</dt>
            <dd>{info.version}</dd>
          </div>
          <div className="detail">
            <dt>Build architecture</dt>
            <dd>
              {info.architecture === "x86_64" ? "x64" : info.architecture}
            </dd>
          </div>
          <div className="detail">
            <dt>Operating system</dt>
            <dd>{info.osVersion ?? strings.unavailable}</dd>
          </div>
          <div className="detail">
            <dt>Started at (local time)</dt>
            <dd>{new Date(info.startedAtMs).toLocaleString()}</dd>
          </div>
          <div className="detail">
            <dt>Backend</dt>
            <dd>{info.backendStatus}</dd>
          </div>
        </dl>
      ) : failed ? (
        <>
          <ErrorState>Could not read application information.</ErrorState>
          <div className="card-content">
            <button
              type="button"
              onClick={() => {
                setFailed(false)
                setAttempt(attempt + 1)
              }}
            >
              Retry
            </button>
          </div>
        </>
      ) : (
        <p className="message" role="status">
          Loading application information…
        </p>
      )}
    </Card>
  )
}

function Appearance({
  preferences,
  update,
  notice,
}: {
  preferences: Preferences
  update: (value: Partial<Preferences>) => void
  notice: string
}) {
  const labels = strings.settings
  return (
    <Card title={labels.heading}>
      <div className="settings-fields">
        <label htmlFor="theme">{labels.theme}</label>
        <select
          id="theme"
          value={preferences.theme}
          onChange={(event) =>
            update({ theme: event.target.value as Preferences["theme"] })
          }
        >
          <option value="system">System</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
        <label htmlFor="sidebar-mode">{labels.sidebar}</label>
        <select
          id="sidebar-mode"
          value={preferences.sidebar}
          onChange={(event) =>
            update({ sidebar: event.target.value as Preferences["sidebar"] })
          }
        >
          <option value="expanded">Expanded</option>
          <option value="compact">Compact</option>
        </select>
        <label htmlFor="traffic-units">{labels.units}</label>
        <select
          id="traffic-units"
          value={preferences.units}
          onChange={(event) =>
            update({ units: event.target.value as Preferences["units"] })
          }
        >
          <option value="bytes">Bytes per second (automatic)</option>
          <option value="mbps">Megabits per second (Mbps)</option>
        </select>
        <label htmlFor="technical">{labels.details}</label>
        <input
          id="technical"
          type="checkbox"
          checked={preferences.technical}
          onChange={(event) => update({ technical: event.target.checked })}
        />
      </div>
      {notice && (
        <p className="message" role="status">
          {notice}
        </p>
      )}
    </Card>
  )
}

export function App() {
  const [section, setSection] = useState<Section>("Overview")
  const [selected, setSelected] = useState<string | null>(null)
  const [preferences, setPreferences] = useState(() => {
    try {
      return parsePreferences(localStorage.getItem(preferencesKey))
    } catch {
      return defaults
    }
  })
  const [saveError, setSaveError] = useState(false)
  const [nativeThemeError, setNativeThemeError] = useState(false)
  const content = useRef<HTMLElement>(null)
  const { active, paused, recording } = useDesktopLifecycle(navigate)
  const network = useNetworkSnapshot(active)
  const vpn = useVpnSnapshot(active)
  const incidents = useIncidentStatus(active)
  const compact = preferences.sidebar === "compact"

  function update(value: Partial<Preferences>) {
    const next = { ...preferences, ...value }
    setPreferences(next)
    try {
      localStorage.setItem(preferencesKey, JSON.stringify(next))
      setSaveError(false)
    } catch {
      setSaveError(true)
    }
  }

  function navigate(next: Section) {
    if (next === section) return
    setSection(next)
    if (content.current) content.current.scrollTop = 0
  }

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = preferences.theme
  }, [preferences.theme])

  useEffect(() => {
    let active = true
    getCurrentWindow()
      .setTheme(preferences.theme === "system" ? null : preferences.theme)
      .then(
        () => {
          if (active) setNativeThemeError(false)
        },
        () => {
          if (active) setNativeThemeError(true)
        },
      )
    return () => {
      active = false
    }
  }, [preferences.theme])

  return (
    <PreferencesContext.Provider value={preferences}>
      <div className="app-frame">
        <div className="shell" data-sidebar={preferences.sidebar}>
          <aside className="sidebar">
            <div className="sidebar-brand">
              <div className="brand" aria-label="NetScope">
                <span className="brand-mark" aria-hidden="true">
                  <i />
                  <i />
                  <i />
                </span>
                <span className="nav-label">NetScope</span>
              </div>
              <button
                type="button"
                className="sidebar-toggle"
                aria-controls="net-navigation"
                aria-expanded={!compact}
                title={compact ? strings.expand : strings.collapse}
                aria-label={compact ? strings.expand : strings.collapse}
                onClick={() =>
                  update({ sidebar: compact ? "expanded" : "compact" })
                }
              >
                <Icon name="sidebar" />
              </button>
            </div>
            <nav id="net-navigation" aria-label={strings.navigation}>
              <ul className="nav-list">
                {sections.map((name) => (
                  <NavigationItem
                    key={name}
                    section={name}
                    active={section === name}
                    navigate={() => navigate(name)}
                  />
                ))}
              </ul>
              <ul className="nav-list nav-bottom">
                <NavigationItem
                  section="Settings"
                  active={section === "Settings"}
                  navigate={() => navigate("Settings")}
                />
              </ul>
            </nav>
          </aside>
          <main ref={content} className="workspace">
            <div className="page">
              <PageHeader section={section} />
              {(paused || recording) && (
                <p className="message" role="status">
                  {recording
                    ? "Recording incident. Open Incidents to view or stop the capture."
                    : "Monitoring paused. Network and VPN data are from the last observation."}
                </p>
              )}
              {section === "Overview" ? (
                <div className="overview-layout">
                  <WindowActiveContext.Provider value={active}>
                    <NetworkView
                      section={section}
                      {...network}
                      selected={selected}
                      select={setSelected}
                    />
                  </WindowActiveContext.Provider>
                  <div className="overview-grid">
                    <VpnOverview {...vpn} />
                    <CaptureShortcut
                      {...incidents}
                      paused={paused}
                      open={() => navigate("Incidents")}
                    />
                    <NetworkSources snapshot={network.snapshot} />
                  </div>
                </div>
              ) : section === "Interfaces" ||
                section === "Routes" ||
                section === "DNS" ? (
                <NetworkView
                  key={section}
                  section={section}
                  {...network}
                  selected={selected}
                  select={setSelected}
                />
              ) : section === "VPN" ? (
                <VpnView {...vpn} />
              ) : section === "Connections" ? (
                <VpnConnections {...vpn} />
              ) : section === "Radar" ? (
                <RadarDashboard active={active} />
              ) : section === "Incidents" ? (
                <IncidentsView {...incidents} paused={paused} />
              ) : section === "Settings" ? (
                <>
                  <Appearance
                    preferences={preferences}
                    update={update}
                    notice={[
                      saveError && strings.settings.saveError,
                      nativeThemeError && strings.settings.nativeError,
                    ]
                      .filter(Boolean)
                      .join(" ")}
                  />
                  <DesktopSettings paused={paused} recording={recording} />
                  <ApplicationDetails />
                  <NetworkDiagnostics snapshot={network.snapshot} />
                </>
              ) : (
                <Card title="Experiments">
                  <EmptyState>
                    No experiments are available in this version.
                  </EmptyState>
                </Card>
              )}
            </div>
          </main>
        </div>
      </div>
    </PreferencesContext.Provider>
  )
}
