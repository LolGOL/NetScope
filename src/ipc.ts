import { invoke } from "@tauri-apps/api/core"
import type { ExternalRadarContext } from "./incident-radar"

export interface AppInfo {
  name: string
  version: string
  architecture: string
  osVersion: string | null
  startedAtMs: number
  backendStatus: "ready"
}

export async function getAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info")
}

export interface Source<T> {
  data: T | null
  lastSuccessAtMs: number | null
  pollDurationMs: number | null
  error: { operation: string; code: number | null } | null
  stale: boolean
}

export interface TrafficDirection {
  bytes: string
  unicastPackets: string
  nonUnicastPackets: string
  errors: string
  discards: string
}

interface NetworkInterface {
  id: string
  luid: string
  index: number
  name: string
  description: string
  interfaceType: number
  kind: "hardware" | "software" | "non_hardware"
  status: string
  mtu: number | null
  receiveLinkBps: string | null
  transmitLinkBps: string | null
  receive: TrafficDirection
  transmit: TrafficDirection
}

interface Adapter {
  luid: string
  name: string
  status: string
  addresses: string[]
  dnsServers: string[]
}

interface Route {
  family: "IPv4" | "IPv6"
  destination: string
  prefixLength: number
  nextHop: string | null
  interfaceLuid: string
  interfaceIndex: number
  routeMetric: number
  interfaceMetric: number | null
  isDefault: boolean
}

export interface Sample {
  capturedAtMs: number | null
  monotonicMs: number
  intervalMs: number | null
  rates: Partial<
    Record<
      string,
      {
        receiveBytesPerSecond: number | null
        transmitBytesPerSecond: number | null
      }
    >
  >
}

export interface NetworkSnapshot {
  paused: boolean
  interfaces: Source<NetworkInterface[]>
  adapters: Source<Adapter[]>
  routes: Source<Route[]>
  history: Sample[]
  monotonicMs: number
}

export function getNetworkSnapshot(): Promise<NetworkSnapshot> {
  return invoke<NetworkSnapshot>("get_network_snapshot")
}

interface VpnStatus {
  phase: string | null
  health: string | null
  engine: string | null
  clientVersion: string | null
  engineVersion: string | null
  mode: string | null
  transport: string | null
  generation: string | null
  connectedAtMs: number | null
  mtu: number | null
  tunStack: string | null
  killSwitchBlocking: boolean | null
}

interface VpnSettings {
  mtu: number | null
  mtuAuto: boolean | null
  tunStack: string | null
  killSwitch: boolean | null
}

export interface VpnCounters {
  down: string | null
  up: string | null
  directDown: string | null
  directUp: string | null
}

export type VpnError =
  | "spawn"
  | "io"
  | "closed"
  | "timeout"
  | "malformed"
  | "schema"
  | "frame_limit"
  | "protocol"
  | "tool_missing"
  | "rejected"

export interface VpnSource {
  lastSuccessAtMs: number | null
  durationMs: number | null
  error: VpnError | null
  stale: boolean
}

export type VpnEventKind =
  | "session_changed"
  | "disconnected"
  | "status_changed"
  | "source_available"
  | "source_unavailable"
  | "counters_reset"
  | "measurement_gap"

export type DiagnosticKind =
  | "dns_timeout"
  | "dns_empty_response"
  | "connection_reset"
  | "eof"
  | "transport_error"
  | "reconnect"
  | "unknown"

type DiagnosticSource = "xray" | "ferrum" | "sing_box_tun" | "vendor_journal"

export interface JournalStatus {
  enabled: boolean | null
  received: number
  matched: number | null
  uncertain: boolean
}

export interface VpnSnapshot {
  paused: boolean
  availability:
    "checking" | "not_installed" | "cli_missing" | "unavailable" | "ready"
  mcpVersion: string | null
  mcpError: VpnError | null
  installedVersion: string | null
  status: VpnStatus | null
  statusSource: VpnSource
  settings: VpnSettings | null
  settingsSource: VpnSource
  trafficSource: VpnSource
  trafficTotals: VpnCounters | null
  trafficSinceMs: number | null
  trafficSplit: boolean | null
  history: { atMs: number; values: VpnCounters }[]
  events: {
    atMs: number
    kind: VpnEventKind
    phase: string | null
    health: string | null
    engine: string | null
    generation: string | null
  }[]
  diagnostics: {
    atMs: number
    source: DiagnosticSource
    kind: DiagnosticKind
  }[]
  routes: {
    atMs: number
    route: string | null
    engine: string | null
    error: DiagnosticKind | null
  }[]
  connectionLog: JournalStatus
  connectionSource: VpnSource
  dnsLog: JournalStatus
  dnsSource: VpnSource
  localLogsReadable: number
}

export function getVpnSnapshot(): Promise<VpnSnapshot> {
  return invoke<VpnSnapshot>("get_vpn_snapshot")
}

export type IncidentPhase =
  "idle" | "capturing" | "completed" | "partial" | "failed"

interface IncidentTime {
  monotonicMs: number
  observedAtMs: number | null
}

export interface IncidentOverview {
  id: string
  title: string
  marker: IncidentTime
  phase: IncidentPhase
}

export interface IncidentStatus {
  phase: IncidentPhase
  historyMs: number
  bufferRows: number
  bufferBytes: number
  bufferLimited: boolean
  remainingMs: number
  interfaceIds: number[]
  recent: IncidentOverview[]
}

export interface IncidentRow {
  id: number
  time: IncidentTime
  sourceAtMs: number | null
  source: string
  category: string
  data: unknown
}

export interface IncidentDetail extends IncidentOverview {
  description: string | null
  finished: IncidentTime
  historyMs: number
  followupMs: number
  selectedInterface: number | null
  sources: Record<string, string>
  incomplete: string[]
  externalRadarContext?: ExternalRadarContext
  baseline: IncidentRow[]
  rows: IncidentRow[]
  observations: {
    category: string
    count: number
    evidence: number[]
    detail: unknown
  }[]
}

export type IncidentFormat = "json" | "markdown" | "csv"

export const incidentApi = {
  status: () => invoke<IncidentStatus>("incident_status"),
  start: (
    title: string,
    description: string,
    selectedInterface: number | null,
  ) =>
    invoke<string>("start_incident", { title, description, selectedInterface }),
  stop: () => invoke<void>("stop_incident"),
  list: () =>
    invoke<{ incidents: IncidentOverview[]; invalid: string[] }>(
      "list_incidents",
    ),
  read: (id: string) => invoke<IncidentDetail>("get_incident", { id }),
  save: (id: string) => invoke<void>("save_incident", { id }),
  remove: (id: string) => invoke<void>("delete_incident", { id }),
  export: (id: string, format: IncidentFormat) =>
    invoke<{ path: string; bytes: number }>("export_incident", { id, format }),
}
