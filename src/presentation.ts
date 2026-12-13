export interface Preferences {
  theme: "system" | "light" | "dark"
  sidebar: "expanded" | "compact"
  units: "bytes" | "mbps"
  technical: boolean
}

export const preferencesKey = "netscope.appearance.v1"

export const defaults: Preferences = {
  theme: "system",
  sidebar: "expanded",
  units: "bytes",
  technical: false,
}

export function parsePreferences(raw: string | null): Preferences {
  try {
    const value: unknown = JSON.parse(raw ?? "null")
    if (value === null || typeof value !== "object") return defaults
    const { theme, sidebar, units, technical } = value as Record<
      string,
      unknown
    >
    return {
      theme: theme === "light" || theme === "dark" ? theme : defaults.theme,
      sidebar: sidebar === "compact" ? sidebar : defaults.sidebar,
      units: units === "mbps" ? units : defaults.units,
      technical:
        typeof technical === "boolean" ? technical : defaults.technical,
    }
  } catch {
    return defaults
  }
}

export function formatRate(
  value: number | null | undefined,
  units: Preferences["units"],
) {
  if (value == null) return "N/A"
  const options = { maximumSignificantDigits: 3 }
  if (units === "mbps")
    return `${((value * 8) / 1_000_000).toLocaleString(undefined, options)} Mbps`
  for (const [factor, unit] of [
    [1e9, "GB/s"],
    [1e6, "MB/s"],
    [1e3, "KB/s"],
  ] as const) {
    if (value >= factor)
      return `${(value / factor).toLocaleString(undefined, options)} ${unit}`
  }
  return `${value.toLocaleString(undefined, options)} B/s`
}

type InterfaceIdentity = {
  id: string
  name: string
  status: string
  kind: string
  index: number
}

function priority(item: InterfaceIdentity) {
  if (item.status === "up") return item.kind === "hardware" ? 0 : 1
  return item.status === "not present" ||
    item.status === "down" ||
    item.status === "lower layer down"
    ? 3
    : 2
}

export function orderInterfaces<T extends InterfaceIdentity>(
  items: readonly T[],
) {
  return items
    .slice()
    .sort(
      (a, b) =>
        priority(a) - priority(b) ||
        a.index - b.index ||
        (a.id < b.id ? -1 : Number(a.id > b.id)),
    )
}

export function observedInterface<T extends InterfaceIdentity>(
  items: readonly T[],
  selected: string | null,
) {
  return selected === null
    ? orderInterfaces(items)[0]
    : items.find((item) => item.id === selected)
}
