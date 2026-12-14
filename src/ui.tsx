import { createContext, useContext, useId, useState } from "react"
import type { ReactNode } from "react"
import { defaults } from "./presentation"
import { navigation, strings } from "./strings"
import type { Section } from "./strings"

export const PreferencesContext = createContext(defaults)
export const WindowActiveContext = createContext(true)

const paths: Record<(typeof navigation)[Section]["icon"] | "sidebar", string> =
  {
    activity: "M3 12h4l3-7 4 14 3-7h4",
    shield: "M12 22s7-3 7-10V5l-7-3-7 3v7c0 7 7 10 7 10Z M9 12l2 2 4-4",
    interfaces: "M4 5h16v12H4z M8 21h8 M12 17v4 M8 9h2m4 0h2",
    routes: "M6 18V7m0 11h11m-7-8h7m-3-3 3 3-3 3m0 2 3 3-3 3M3 7l3-3 3 3",
    connections:
      "M9 15l6-6m-5-3 2-2a5 5 0 0 1 7 7l-2 2m-3 5-2 2a5 5 0 0 1-7-7l2-2",
    dns: "M4 5h16v6H4z M4 14h16v6H4z M8 8h.01M8 17h.01m4-9h4m-4 9h4",
    radar: "M12 12l7-7 M12 3a9 9 0 1 0 9 9 M12 7a5 5 0 1 0 5 5 M12 12h.01",
    incident: "M5 4h14v16H5z M8 9h8m-8 4h5m-5 4h3",
    flask: "M9 3h6m-5 0v7l-5 7a2 2 0 0 0 2 3h10a2 2 0 0 0 2-3l-5-7V3M8 15h8",
    settings:
      "M10 3h4l1 3 3 1 2 3-2 2v2l2 2-2 3-3 1-1 2h-4l-1-2-3-1-2-3 2-2v-2l-2-2 2-3 3-1Z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
    sidebar: "M3 5h18v14H3z M9 5v14",
  }

export function Icon({ name }: { name: keyof typeof paths }) {
  return (
    <svg
      className="icon"
      viewBox="0 0 24 24"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.65"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={paths[name]} />
    </svg>
  )
}

export function NavigationItem({
  section,
  active,
  navigate,
}: {
  section: Section
  active: boolean
  navigate: () => void
}) {
  return (
    <li>
      <button
        type="button"
        aria-current={active ? "page" : undefined}
        aria-label={section}
        title={section}
        onClick={navigate}
      >
        <Icon name={navigation[section].icon} />
        <span className="nav-label">{section}</span>
      </button>
    </li>
  )
}

export function PageHeader({ section }: { section: Section }) {
  return (
    <header className="page-header">
      <h1>{section}</h1>
      <p>{navigation[section].description}</p>
    </header>
  )
}

export function SectionHeader({
  title,
  aside,
}: {
  title: string
  aside?: ReactNode
}) {
  return (
    <header className="panel-header">
      <h2>{title}</h2>
      {aside}
    </header>
  )
}

export function Card({
  title,
  aside,
  children,
  className = "",
}: {
  title: string
  aside?: ReactNode
  children: ReactNode
  className?: string
}) {
  return (
    <section className={`panel ${className}`} aria-label={title}>
      <SectionHeader title={title} aside={aside} />
      {children}
    </section>
  )
}

export function MetricCard({
  label,
  children,
  tone,
}: {
  label: string
  children: ReactNode
  tone: "receive" | "transmit"
}) {
  return (
    <div className={`metric ${tone}`}>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  )
}

export function StatusIndicator({
  children,
  tone = "neutral",
}: {
  children: ReactNode
  tone?: "good" | "warning" | "error" | "neutral"
}) {
  return <span className={`status-indicator ${tone}`}>{children}</span>
}

export function EmptyState({ children }: { children: ReactNode }) {
  return <p className="message empty-state">{children}</p>
}

export function ErrorState({ children }: { children: ReactNode }) {
  return (
    <p className="message error-state" role="alert">
      {children}
    </p>
  )
}

export function Tooltip({
  label,
  children,
}: {
  label: string
  children: ReactNode
}) {
  const id = useId()
  return (
    <span className="term" tabIndex={0} aria-describedby={id}>
      {label}
      <span role="tooltip" id={id}>
        {children}
      </span>
    </span>
  )
}

export function ExpandableSection({
  label,
  children,
  technical = true,
}: {
  label: ReactNode
  children: ReactNode
  technical?: boolean
}) {
  const preferences = useContext(PreferencesContext)
  const [open, setOpen] = useState<boolean>()
  return (
    <details
      open={open ?? (technical && preferences.technical)}
      onToggle={(event) => {
        if (
          event.currentTarget.open !==
          (open ?? (technical && preferences.technical))
        )
          setOpen(event.currentTarget.open)
      }}
    >
      <summary>{label}</summary>
      {children}
    </details>
  )
}

export function DataTable({
  label,
  headers,
  rows,
}: {
  label: string
  headers: ReactNode[]
  rows: { key: string; cells: ReactNode[] }[]
}) {
  const [page, setPage] = useState(0)
  const size = 50
  const pages = Math.max(1, Math.ceil(rows.length / size))
  const current = Math.min(page, pages - 1)
  return (
    <>
      <div className="table-scroll" tabIndex={0} aria-label={label}>
        <table aria-label={label}>
          <thead>
            <tr>
              {headers.map((cell, index) => (
                <th key={index} scope="col">
                  {cell}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows
              .slice(current * size, (current + 1) * size)
              .map(({ key, cells }) => (
                <tr key={key}>
                  {cells.map((cell, index) => (
                    <td key={index}>{cell ?? strings.unavailable}</td>
                  ))}
                </tr>
              ))}
          </tbody>
        </table>
      </div>
      {pages > 1 && (
        <div className="table-pages">
          <button
            type="button"
            disabled={current === 0}
            onClick={() => setPage(current - 1)}
          >
            Previous
          </button>
          <span>
            Page {current + 1} of {pages} · {rows.length} rows
          </span>
          <button
            type="button"
            disabled={current >= pages - 1}
            onClick={() => setPage(current + 1)}
          >
            Next
          </button>
        </div>
      )}
    </>
  )
}
