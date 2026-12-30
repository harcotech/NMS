import { type PointerEvent, type ReactNode, useState } from 'react'
import { Link } from 'react-router'

import { axisTime, duration, stamp } from '@/lib/format'
import { type Span, spanAt } from '@/lib/timeline'

const DAY_MS = 86_400_000
const TICKS = [0, 0.25, 0.5, 0.75, 1]
/** Lebar terkecil gangguan, supaya yang hanya beberapa detik tetap terlihat. */
const MIN_PX = 3
const ORDER = ['up', 'degraded', 'down', 'unknown'] as const

/** Makin parah makin tinggi, jadi status tidak hanya dibedakan warna. */
const LOOK: Record<Span['status'], string> = {
  up: 'h-3 bg-[#0ca30c]',
  degraded: 'h-5 bg-[#d99a00]',
  down: 'h-7 bg-[#d03b3b]',
  unknown: 'h-1.5 bg-slate-400',
}

export type StateLabels = Record<Span['status'], string>

export interface TimelineRow {
  id: string
  name: string
  to: string
  list: Span[]
  /** Isi pita dalam kata-kata, untuk pembaca layar. */
  label: string
  aside: ReactNode
  detail?: ReactNode
}

interface Pointed {
  id: string
  span: Span
  /** Letak penunjuk, 0 sampai 1. */
  at: number
}

/** Satu pita waktu per baris. Di panel sempit, pitanya turun ke bawah nama. */
export function StateTimeline({
  rows,
  from,
  to,
  labels,
  more,
}: {
  rows: TimelineRow[]
  from: number
  to: number
  labels: StateLabels
  more?: ReactNode
}) {
  const [pointed, setPointed] = useState<Pointed>()
  return (
    <div className="@container">
      <ul className="space-y-3 @3xl:space-y-1">
        {rows.map(({ id, name, to: href, list, label, aside, detail }) => (
          <li key={id} className="flex flex-wrap items-center justify-between gap-x-4 @3xl:grid @3xl:grid-cols-[15rem_1fr_13rem]">
            <Link to={href} className="min-w-0 font-medium wrap-anywhere hover:underline">
              {name}
            </Link>
            <Band
              label={`${name}: ${label}`}
              labels={labels}
              list={list}
              from={from}
              to={to}
              pointed={pointed?.id === id ? pointed : undefined}
              onPoint={(point) => setPointed(point && { id, ...point })}
            />
            <div className="ml-auto text-xs text-muted-foreground tabular-nums">{aside}</div>
            {detail && <div className="order-last basis-full text-xs @3xl:order-none @3xl:col-span-3">{detail}</div>}
          </li>
        ))}
      </ul>
      <div className="mt-1 flex justify-between text-xs text-muted-foreground tabular-nums @3xl:mr-[14rem] @3xl:ml-[16rem]" aria-hidden>
        {TICKS.map((tick) => (
          <span key={tick}>{axisTime(from + tick * (to - from), to - from > DAY_MS)}</span>
        ))}
      </div>
      <ul className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
        {ORDER.map((status) => (
          <li key={status} className="flex items-center gap-1.5">
            <span className={`w-3 rounded-xs ${LOOK[status]}`} aria-hidden /> {labels[status]}
          </li>
        ))}
        {more && <li className="ml-auto">{more}</li>}
      </ul>
    </div>
  )
}

function Band({
  label,
  labels,
  list,
  from,
  to,
  pointed,
  onPoint,
}: {
  label: string
  labels: StateLabels
  list: Span[]
  from: number
  to: number
  pointed: Pointed | undefined
  onPoint: (point: Omit<Pointed, 'id'> | undefined) => void
}) {
  // Yang up digambar lebih dulu, supaya tidak menutupi gangguan yang sangat singkat.
  const drawn = list.toSorted((a, b) => Number(b.status === 'up') - Number(a.status === 'up'))
  const percent = (time: number) => (100 * (time - from)) / (to - from)
  const point = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect()
    if (box.width === 0) return
    const at = Math.min(1, Math.max(0, (event.clientX - box.left) / box.width))
    const span = spanAt(list, from + at * (to - from), (4 / box.width) * (to - from))
    onPoint(span && { span, at })
  }
  return (
    <div
      role="img"
      aria-label={label}
      className="relative order-last h-8 basis-full @3xl:order-none"
      onPointerMove={point}
      onPointerDown={point}
      // Di layar sentuh keterangannya tetap terbuka setelah jari diangkat.
      onPointerLeave={(event) => event.pointerType === 'mouse' && onPoint(undefined)}
    >
      {drawn.map((span) => (
        <span
          key={span.from}
          className={`absolute top-1/2 -translate-y-1/2 rounded-xs ${LOOK[span.status]}`}
          style={{
            left: `min(${percent(span.from)}%, calc(100% - ${MIN_PX}px))`,
            width: `max(${percent(span.to) - percent(span.from)}%, ${span.status === 'up' ? 0 : MIN_PX}px)`,
          }}
        />
      ))}
      {pointed && (
        <div
          className="pointer-events-none absolute top-full z-10 w-max max-w-full space-y-1 rounded-lg border bg-popover p-2 text-xs text-popover-foreground shadow-md"
          style={pointed.at < 0.5 ? { left: `${100 * pointed.at}%` } : { right: `${100 * (1 - pointed.at)}%` }}
        >
          <p className="flex items-center gap-2 font-medium">
            <span className={`w-3 rounded-xs ${LOOK[pointed.span.status]}`} aria-hidden />
            {labels[pointed.span.status]}, {duration(pointed.span.to - pointed.span.since)}
          </p>
          <p className="text-muted-foreground tabular-nums">
            {stamp(pointed.span.since)} sampai {pointed.span.to >= to ? 'sekarang' : stamp(pointed.span.to)}
          </p>
        </div>
      )}
    </div>
  )
}
