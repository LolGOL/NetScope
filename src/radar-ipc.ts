import { invoke } from "@tauri-apps/api/core"
import type { Dashboard, RadarPreferences } from "./radar-model"

export const radarApi = {
  dashboard: () => invoke<Dashboard>("get_radar_dashboard"),
  configure: (preferences: RadarPreferences) =>
    invoke<void>("set_radar_preferences", { preferences }),
  refresh: () => invoke<boolean>("refresh_radar"),
  network: () => invoke<boolean>("detect_radar_network"),
}
