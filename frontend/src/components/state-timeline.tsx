import { type CSSProperties, type PointerEvent, type ReactNode, useMemo, useState } from 'react'
import { Link } from 'react-router'

import { axisTime, duration, stamp } from '@/lib/format'
import { cells, type Span } from '@/lib/timeline'

const DAY_MS = 86_400_000
const TICKS = [0, 0.25, 0.5, 0.75, 1]
/** Jumlah balok per baris; di layar HP lebarnya masih sekitar 3 piksel. */
const CELLS = 60
const ORDER = ['up', 'degraded', 'down', 'unknown'] as const

/** Makin parah makin tinggi, jadi status tidak hanya dibedakan warna. Tanpa data hanya garis redup. */
const LOOK: Record<Span['status'], string> = {
  up: 'h-3/4 bg-[#0ca30c]',
  degraded: 'h-[88%] bg-[#d99a00]',
  down: 'h-full bg-[#d03b3b]',
  unknown: 'h-1 bg-muted-foreground/35',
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
  /** Nomor balok yang ditunjuk. */
  cell: number
}

/** Satu deret balok per baris. Baloknya meninggi mengisi ruang di panelnya, sampai batas yang masih enak dilihat. */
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
  const shown = ORDER.filter((status) => rows.some(({ list }) => list.some((span) => span.status === status)))
  return (
    <div className="flex flex-1 flex-col">
      <ul
        className="flex max-h-[calc(var(--rows)*6.5rem)] min-h-min flex-1 flex-col gap-3"
        style={{ '--rows': rows.length } as CSSProperties}
      >
        {rows.map(({ id, name, to: href, list, label, aside, detail }) => (
          <li
            key={id}
            className="grid max-h-23 min-h-min flex-1 grid-cols-[1fr_auto] grid-rows-[auto_minmax(2rem,1fr)] items-center gap-x-4 gap-y-1"
          >
            <Link to={href} className="min-w-0 font-medium wrap-anywhere hover:underline">
              {name}
            </Link>
            <div className="text-right text-xs text-muted-foreground tabular-nums">{aside}</div>
            <Band
              label={`${name}: ${label}`}
              labels={labels}
              list={list}
              from={from}
              to={to}
              pointed={pointed?.id === id ? pointed.cell : undefined}
              onPoint={(cell) => setPointed(cell === undefined ? undefined : { id, cell })}
            />
            {detail && <div className="col-span-full text-xs">{detail}</div>}
          </li>
        ))}
      </ul>
      <div className="mt-1 flex justify-between text-xs text-muted-foreground tabular-nums" aria-hidden>
        {TICKS.map((tick) => (
          <span key={tick}>{axisTime(from + tick * (to - from), to - from > DAY_MS)}</span>
        ))}
      </div>
      <ul className="mt-auto flex flex-wrap items-center gap-x-4 gap-y-1 pt-3 text-xs text-muted-foreground">
        {shown.map((status) => (
          <li key={status} className="flex items-center gap-1.5">
            <Swatch status={status} /> {labels[status]}
          </li>
        ))}
        {more && <li className="ml-auto">{more}</li>}
      </ul>
    </div>
  )
}

function Swatch({ status }: { status: Span['status'] }) {
  return (
    <span className="flex h-4 w-1.5 items-center" aria-hidden>
      <span className={`w-full rounded-xs ${LOOK[status]}`} />
    </span>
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
  pointed: number | undefined
  onPoint: (cell: number | undefined) => void
}) {
  const row = useMemo(() => cells(list, from, to, CELLS), [list, from, to])
  const point = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect()
    if (box.width === 0) return
    const cell = Math.floor((CELLS * (event.clientX - box.left)) / box.width)
    onPoint(Math.min(CELLS - 1, Math.max(0, cell)))
  }
  const span = pointed === undefined ? undefined : row[pointed]
  return (
    <div
      role="img"
      aria-label={label}
      className="relative col-span-full flex h-full items-center gap-px sm:gap-0.5"
      onPointerMove={point}
      onPointerDown={point}
      // Di layar sentuh keterangannya tetap terbuka setelah jari diangkat.
      onPointerLeave={(event) => event.pointerType === 'mouse' && onPoint(undefined)}
    >
      {row.map(({ status }, cell) => (
        <span
          key={cell}
          className={`min-w-0 flex-1 rounded-xs ${LOOK[status]} ${cell === pointed ? 'ring-2 ring-foreground/60' : ''}`}
        />
      ))}
      {pointed !== undefined && span && (
        <div
          className="pointer-events-none absolute top-full z-10 mt-1 w-max max-w-full space-y-1 rounded-lg border bg-popover p-2 text-xs text-popover-foreground shadow-md"
          style={
            pointed < CELLS / 2
              ? { left: `${(100 * pointed) / CELLS}%` }
              : { right: `${100 - (100 * (pointed + 1)) / CELLS}%` }
          }
        >
          <p className="flex items-center gap-2 font-medium">
            <Swatch status={span.status} /> {labels[span.status]}, {duration(span.to - span.since)}
          </p>
          <p className="text-muted-foreground tabular-nums">
            {stamp(span.since)} sampai {span.to >= to ? 'sekarang' : stamp(span.to)}
          </p>
        </div>
      )}
    </div>
  )
}
