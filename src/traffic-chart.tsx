import { memo, useContext, useEffect, useMemo, useRef, useState } from "react"
import type { Sample } from "./ipc"
import { formatRate } from "./presentation"
import { PreferencesContext, WindowActiveContext } from "./ui"

const windowMs = 60_000
const directions = [
  {
    key: "receiveBytesPerSecond",
    label: "Download",
    token: "--accent",
    dash: [],
  },
  {
    key: "transmitBytesPerSecond",
    label: "Upload",
    token: "--upload",
    dash: [5, 3],
  },
] as const

export const TrafficChart = memo(function TrafficChart({
  samples,
  now,
  id,
}: {
  samples: Sample[]
  now: number
  id?: string
}) {
  const { units, theme } = useContext(PreferencesContext)
  const active = useContext(WindowActiveContext)
  const canvas = useRef<HTMLCanvasElement>(null)
  const [pointer, setPointer] = useState<number>()
  const { points, hasData, peak } = useMemo(() => {
    const points = samples
      .filter(
        (sample) =>
          sample.monotonicMs >= now - windowMs && sample.monotonicMs <= now,
      )
      .map((sample) => ({
        ...sample,
        x: (sample.monotonicMs - now + windowMs) / windowMs,
        rate: id ? sample.rates[id] : undefined,
      }))
    const rates = points.flatMap(({ rate }) =>
      directions.flatMap(({ key }) => rate?.[key] ?? []),
    )
    const rawPeak = Math.max(1, ...rates)
    const magnitude = 10 ** Math.floor(Math.log10(rawPeak))
    const peak =
      ([1, 2, 5, 10].find((step) => step * magnitude >= rawPeak) ?? 10) *
      magnitude
    return { points, hasData: rates.length > 0, peak }
  }, [samples, now, id])
  const nearest =
    pointer === undefined
      ? undefined
      : points.reduce<(typeof points)[number] | undefined>(
          (closest, point) =>
            !closest ||
            Math.abs(point.x - pointer) < Math.abs(closest.x - pointer)
              ? point
              : closest,
          undefined,
        )
  const inspected =
    nearest && pointer !== undefined && Math.abs(nearest.x - pointer) <= 0.035
      ? nearest
      : undefined

  useEffect(() => {
    if (!active) return
    const element = canvas.current
    const context = element?.getContext("2d")
    if (!element || !context) return
    const media = matchMedia("(prefers-color-scheme: dark)")
    const dpi = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
    function draw() {
      if (!element || !context) return
      const { width, height } = element.getBoundingClientRect()
      if (width <= 0 || height <= 0) return
      const scale = window.devicePixelRatio
      const pixelWidth = Math.round(width * scale)
      const pixelHeight = Math.round(height * scale)
      if (element.width !== pixelWidth) element.width = pixelWidth
      if (element.height !== pixelHeight) element.height = pixelHeight
      context.resetTransform()
      context.clearRect(0, 0, pixelWidth, pixelHeight)
      context.setTransform(scale, 0, 0, scale, 0, 0)
      const style = getComputedStyle(element)
      const x = (fraction: number) => 2 + fraction * (width - 4)
      const y = (rate: number) => height - 3 - (rate / peak) * (height - 6)
      context.setLineDash([])
      context.lineWidth = 1
      context.strokeStyle = style.getPropertyValue("--border")
      context.beginPath()
      for (const fraction of [0, 0.25, 0.5, 0.75, 1]) {
        context.moveTo(x(0), y(peak * fraction))
        context.lineTo(x(1), y(peak * fraction))
        context.moveTo(x(fraction), y(0))
        context.lineTo(x(fraction), y(peak))
      }
      context.stroke()
      for (const { key, token, dash } of directions) {
        context.strokeStyle = style.getPropertyValue(token)
        context.fillStyle = context.strokeStyle
        context.setLineDash([...dash])
        context.lineWidth = 1.75
        context.beginPath()
        let previous: number | undefined
        for (const point of points) {
          const rate = point.rate?.[key]
          if (rate == null) {
            previous = undefined
            continue
          }
          const position = x(point.x)
          const height = y(rate)
          if (previous !== undefined && point.monotonicMs - previous <= 3_000)
            context.lineTo(position, height)
          else {
            context.moveTo(position, height)
            context.fillRect(position - 1, height - 1, 2, 2)
          }
          previous = point.monotonicMs
        }
        context.stroke()
      }
      if (inspected) {
        context.setLineDash([3, 3])
        context.strokeStyle = style.getPropertyValue("--muted")
        context.lineWidth = 1
        context.beginPath()
        context.moveTo(x(inspected.x), y(0))
        context.lineTo(x(inspected.x), y(peak))
        context.stroke()
      }
    }
    const observer = new ResizeObserver(draw)
    observer.observe(element)
    media.addEventListener("change", draw)
    dpi.addEventListener("change", draw)
    draw()
    return () => {
      observer.disconnect()
      media.removeEventListener("change", draw)
      dpi.removeEventListener("change", draw)
    }
  }, [active, points, peak, inspected, theme])

  return (
    <figure className="traffic-chart">
      <figcaption>
        <span>Last 60 seconds</span>
        <span className="chart-legend">
          <span className="receive">Download</span>
          <span className="transmit">Upload</span>
        </span>
      </figcaption>
      <div className="chart-scale">
        <span>{formatRate(peak, units)}</span>
        <span>{formatRate(peak / 2, units)}</span>
        <span>{formatRate(0, units)}</span>
      </div>
      <div
        className="chart-plot"
        onPointerMove={(event) => {
          const bounds = event.currentTarget.getBoundingClientRect()
          setPointer((event.clientX - bounds.left) / bounds.width)
        }}
        onPointerLeave={() => setPointer(undefined)}
      >
        <canvas
          ref={canvas}
          role="img"
          aria-label={
            hasData
              ? "Download and upload over the last 60 seconds"
              : "No rate measurements in the last 60 seconds"
          }
        />
        {!hasData && (
          <span className="chart-empty">
            No rate measurements in this window
          </span>
        )}
        {inspected && (
          <div className="chart-readout">
            {inspected.capturedAtMs === null
              ? `${Math.round((now - inspected.monotonicMs) / 1000)} s ago`
              : new Date(inspected.capturedAtMs).toLocaleTimeString()}
            {directions.map(({ key, label }) => (
              <span key={key}>
                {label} {formatRate(inspected.rate?.[key], units)}
              </span>
            ))}
          </div>
        )}
      </div>
      <div className="chart-time">
        <span>60 s ago</span>
        <span>45 s</span>
        <span>30 s</span>
        <span>15 s</span>
        <span>Now</span>
      </div>
    </figure>
  )
})
