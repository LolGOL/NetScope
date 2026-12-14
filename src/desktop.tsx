import { useEffect, useEffectEvent, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { Card } from "./ui"

type Destination = "Incidents" | "Settings"
type Autostart =
  "disabled" | "registered" | "moved" | "conflict" | "unavailable"

const autostartStatus: Record<Autostart, string> = {
  disabled: "No NetScope startup entry.",
  registered: "This copy is registered in Windows Startup.",
  moved: "The startup entry points to another NetScope path.",
  conflict: "The NetScope startup entry contains a different command.",
  unavailable: "Windows startup registration is unavailable.",
}

interface DesktopState {
  active: boolean
  destination: Destination | null
  revision: number
  navigation: number
  paused: boolean
  recording: boolean
}

interface Preferences {
  minimizeToTray: boolean
  closeToTray: boolean
  startInTray: boolean
  hotkeyEnabled: boolean
  hotkey: string
  notifications: boolean
}

interface DesktopPreferences {
  preferences: Preferences
  trayAvailable: boolean
  nativeAvailable: boolean
  hotkeyError: string | null
  autostart: Autostart
}

export function useDesktopLifecycle(navigate: (page: Destination) => void) {
  const [active, setActive] = useState(!document.hidden)
  const [monitoring, setMonitoring] = useState({
    paused: false,
    recording: false,
  })
  const openPage = useEffectEvent(navigate)

  useEffect(() => {
    let disposed = false
    let revision = -1
    let navigation = 0
    let nativeActive = true
    const refresh = () => setActive(nativeActive && !document.hidden)
    const apply = (state: DesktopState) => {
      if (disposed || state.revision <= revision) return
      revision = state.revision
      nativeActive = state.active
      setMonitoring({ paused: state.paused, recording: state.recording })
      refresh()
      if (state.destination && state.navigation > navigation) {
        navigation = state.navigation
        openPage(state.destination)
      }
    }

    document.addEventListener("visibilitychange", refresh)
    const subscription = listen<DesktopState>("desktop-state", ({ payload }) =>
      apply(payload),
    )
    void subscription
      .then(() => {
        if (!disposed)
          return invoke<DesktopState>("get_desktop_state").then(apply)
      })
      .catch(() => {
        if (!disposed) refresh()
      })
    return () => {
      disposed = true
      document.removeEventListener("visibilitychange", refresh)
      void subscription.then((unlisten) => unlisten()).catch(() => {})
    }
  }, [])

  return { active, ...monitoring }
}

export function DesktopSettings({
  paused,
  recording,
}: {
  paused: boolean
  recording: boolean
}) {
  const [desktop, setDesktop] = useState<DesktopPreferences>()
  const [hotkey, setHotkey] = useState("")
  const [hotkeyEnabled, setHotkeyEnabled] = useState(false)
  const [saving, setSaving] = useState(false)
  const [notice, setNotice] = useState("")

  useEffect(() => {
    let active = true
    invoke<DesktopPreferences>("get_desktop_preferences").then(
      (settings) => {
        if (active) {
          setDesktop(settings)
          setHotkey(settings.preferences.hotkey)
          setHotkeyEnabled(settings.preferences.hotkeyEnabled)
        }
      },
      () => {
        if (active) setNotice("Desktop settings could not be loaded.")
      },
    )
    return () => {
      active = false
    }
  }, [])

  async function run(action: () => Promise<void>) {
    if (saving) return
    setSaving(true)
    setNotice("")
    try {
      await action()
    } catch (error) {
      setNotice(typeof error === "string" ? error : "Desktop request failed.")
    } finally {
      setSaving(false)
    }
  }

  function update(changes: Partial<Preferences>, retryHotkey = false) {
    if (!desktop) return
    const preferences = { ...desktop.preferences, ...changes }
    return run(async () => {
      const settings = await invoke<DesktopPreferences>(
        "set_desktop_preferences",
        {
          preferences,
          retryHotkey,
        },
      )
      setDesktop(settings)
      if (retryHotkey) setNotice("Hotkey settings saved.")
    })
  }

  return (
    <Card title="Desktop">
      <div className="settings-fields">
        <label htmlFor="windows-autostart">Launch at Windows sign-in</label>
        <input
          id="windows-autostart"
          type="checkbox"
          aria-describedby="autostart-status"
          checked={
            desktop?.autostart === "registered" ||
            desktop?.autostart === "moved"
          }
          disabled={
            !desktop ||
            saving ||
            desktop.autostart === "unavailable" ||
            desktop.autostart === "conflict"
          }
          onChange={(event) => {
            const enabled = event.target.checked
            void run(async () => {
              setDesktop(
                await invoke<DesktopPreferences>("set_windows_autostart", {
                  enabled,
                }),
              )
            })
          }}
        />
        <label htmlFor="start-in-tray">Start in tray at sign-in</label>
        <input
          id="start-in-tray"
          type="checkbox"
          checked={desktop?.preferences.startInTray ?? false}
          disabled={!desktop?.trayAvailable || saving}
          onChange={(event) =>
            void update({ startInTray: event.target.checked })
          }
        />
        {desktop?.autostart === "moved" && (
          <button
            type="button"
            disabled={saving}
            onClick={() =>
              void run(async () => {
                setDesktop(
                  await invoke<DesktopPreferences>("set_windows_autostart", {
                    enabled: true,
                  }),
                )
              })
            }
          >
            Register this copy
          </button>
        )}
      </div>
      {desktop && (
        <p id="autostart-status" className="message" role="status">
          {autostartStatus[desktop.autostart]}
        </p>
      )}
      <div className="settings-fields">
        <label htmlFor="minimize-to-tray">Minimize to tray</label>
        <input
          id="minimize-to-tray"
          type="checkbox"
          checked={desktop?.preferences.minimizeToTray ?? false}
          disabled={!desktop?.trayAvailable || saving}
          onChange={(event) =>
            void update({ minimizeToTray: event.target.checked })
          }
        />
        <label htmlFor="close-to-tray">Close to tray</label>
        <input
          id="close-to-tray"
          type="checkbox"
          checked={desktop?.preferences.closeToTray ?? false}
          disabled={!desktop?.trayAvailable || saving}
          onChange={(event) =>
            void update({ closeToTray: event.target.checked })
          }
        />
        <label htmlFor="incident-notifications">Incident notifications</label>
        <input
          id="incident-notifications"
          type="checkbox"
          checked={desktop?.preferences.notifications ?? false}
          disabled={!desktop?.nativeAvailable || saving}
          onChange={(event) =>
            void update({ notifications: event.target.checked })
          }
        />
      </div>
      <form
        className="settings-fields"
        onSubmit={(event) => {
          event.preventDefault()
          void update(
            {
              hotkeyEnabled,
              hotkey: hotkeyEnabled ? hotkey : desktop?.preferences.hotkey,
            },
            true,
          )
        }}
      >
        <label htmlFor="incident-hotkey-enabled">Global incident hotkey</label>
        <input
          id="incident-hotkey-enabled"
          type="checkbox"
          checked={hotkeyEnabled}
          disabled={!desktop?.nativeAvailable || saving}
          onChange={(event) => setHotkeyEnabled(event.target.checked)}
        />
        <label htmlFor="incident-hotkey">Combination</label>
        <input
          id="incident-hotkey"
          value={hotkey}
          maxLength={64}
          disabled={!desktop?.nativeAvailable || !hotkeyEnabled || saving}
          onChange={(event) => setHotkey(event.target.value)}
        />
        <button type="submit" disabled={!desktop?.nativeAvailable || saving}>
          Save hotkey
        </button>
      </form>
      <div className="settings-fields">
        <button
          type="button"
          disabled={saving || recording}
          onClick={() =>
            void run(() => invoke("set_monitoring_paused", { paused: !paused }))
          }
        >
          {paused ? "Resume monitoring" : "Pause monitoring"}
        </button>
        {recording && <span>Stop the current capture before pausing.</span>}
      </div>
      {desktop?.trayAvailable === false && (
        <p className="message" role="status">
          The system tray is unavailable.
        </p>
      )}
      {desktop?.hotkeyError && (
        <p className="message" role="status">
          {desktop.hotkeyError}
        </p>
      )}
      {notice && (
        <p className="message" role="status">
          {notice}
        </p>
      )}
    </Card>
  )
}
