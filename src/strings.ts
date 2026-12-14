export const navigation = {
  Overview: {
    icon: "activity",
    description: "Live traffic and the state of your data sources.",
  },
  VPN: {
    icon: "shield",
    description:
      "Connection, tunnel settings and events reported by StealthSurf.",
  },
  Interfaces: {
    icon: "interfaces",
    description: "Physical and software interfaces reported by Windows.",
  },
  Routes: {
    icon: "routes",
    description: "Configured IPv4 and IPv6 routes from Windows.",
  },
  Connections: {
    icon: "connections",
    description: "Routing observations from the StealthSurf journal.",
  },
  DNS: {
    icon: "dns",
    description: "DNS servers configured for each Windows interface.",
  },
  Radar: {
    icon: "radar",
    description: "External connection measurements from StealthSurf Radar.",
  },
  Incidents: {
    icon: "incident",
    description: "Capture the network context around a moment you noticed.",
  },
  Experiments: {
    icon: "flask",
    description: "Experimental diagnostic workflows.",
  },
  Settings: {
    icon: "settings",
    description: "Appearance, units and application information.",
  },
} as const

export type Section = keyof typeof navigation

export const strings = {
  navigation: "Main navigation",
  collapse: "Collapse sidebar",
  expand: "Expand sidebar",
  unavailable: "Not available",
  linkSpeed:
    "The link speed reported by Windows, separate from measured transfer rates.",
  mtu: "Maximum transmission unit, the largest packet size allowed on this interface.",
  generation: "The session revision reported by StealthSurf.",
  index: "The numeric identifier Windows uses for this interface.",
  routeMetric: "A cost used by Windows when choosing between routes.",
  discards:
    "Packets dropped by the interface without a reported transmission error.",
  mcp: "Model Context Protocol, the local read-only interface NetScope uses to query StealthSurf.",
  coverage: "Which sources contributed observations during the capture window.",
  stale: "The source last reported these values before its latest poll failed.",
  settings: {
    heading: "Appearance",
    theme: "Theme",
    sidebar: "Sidebar",
    units: "Traffic units",
    details: "Show technical details by default",
    saveError: "Settings could not be saved. Changes apply to this session.",
    nativeError: "The Windows title bar theme could not be applied.",
  },
} as const
