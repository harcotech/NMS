import { type CSSProperties, type PointerEvent, type ReactNode, useMemo, useState } from 'react'
import { Link } from 'react-router'

import { axisTime, duration, stamp } from '@/lib/format'
import { cells, type Span } from '@/lib/timeline'

const DAY_MS = 86_400_000
const TICKS = [0, 0.25, 0.5, 0.75, 1]
/** Jumlah balok per baris: 15 menit per balok di rentang 24 jam. Di layar HP lebarnya masih sekitar 2 piksel. */
const CELLS = 96
const ORDER = ['up', 'degraded', 'down', 'unknown'] as const

/** Yang normal dibuat tenang, supaya gangguan yang menonjol. */
const COLOR: Record<Span['status'], string> = {
  up: 'bg-[#0ca30c]/75',
  degraded: 'bg-[#d99a00]',
  down: 'bg-[#d03b3b]',
  unknown: 'bg-muted-foreground/30',
}

/** Makin parah makin tinggi, jadi status tidak hanya dibedakan warna. */
const HEIGHT: Record<Span['status'], string> = { up: 'h-3.5', degraded: 'h-4.5', down: 'h-6', unknown: 'h-1' }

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

/** Satu deret balok per baris. Di panel sempit, deretnya turun ke bawah nama. */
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
    <div className="@container flex flex-1 flex-col">
      {/* Bila panel di sebelahnya lebih tinggi, barisnya merenggang sedikit, bukan menyisakan ruang kosong. */}
      <ul
        className="flex flex-col gap-2 @2xl:grow @2xl:gap-1 @2xl:*:grow @2xl:max-h-[calc(var(--rows)*2.75rem)]"
        style={{ '--rows': rows.length + rows.filter(({ detail }) => detail).length / 2 } as CSSProperties}
      >
        {rows.map(({ id, name, to: href, list, label, aside, detail }) => (
          <li
            key={id}
            className="grid grid-cols-[1fr_auto] items-center gap-x-4 gap-y-0.5 @2xl:grid-cols-[10rem_1fr_11.5rem] @4xl:grid-cols-[12rem_1fr_12rem]"
          >
            <Link
              to={href}
              title={name}
              className="min-w-0 font-medium wrap-anywhere hover:underline @2xl:truncate"
            >
              {name}
            </Link>
            <div className="text-right text-xs text-muted-foreground tabular-nums @2xl:order-1">{aside}</div>
            <Band
              label={`${name}: ${label}`}
              labels={labels}
              list={list}
              from={from}
              to={to}
              pointed={pointed?.id === id ? pointed.cell : undefined}
              onPoint={(cell) => setPointed(cell === undefined ? undefined : { id, cell })}
            />
            {detail && <div className="order-2 col-span-full text-xs">{detail}</div>}
          </li>
        ))}
      </ul>
      <div
        className="mt-1 flex justify-between text-xs text-muted-foreground tabular-nums @2xl:mr-[12.5rem] @2xl:ml-[11rem] @4xl:mx-[13rem]"
        aria-hidden
      >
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
  return <span className={`size-2 shrink-0 rounded-full ${COLOR[status]}`} aria-hidden />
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
      className="relative col-span-full flex h-7 items-center gap-px @lg:gap-0.5 @2xl:col-span-1 @2xl:gap-px @4xl:gap-0.5"
      onPointerMove={point}
      onPointerDown={point}
      // Di layar sentuh keterangannya tetap terbuka setelah jari diangkat.
      onPointerLeave={(event) => event.pointerType === 'mouse' && onPoint(undefined)}
    >
      {row.map(({ status }, cell) => (
        <span
          key={cell}
          className={`min-w-0 flex-1 rounded-full ${COLOR[status]} ${HEIGHT[status]} ${cell === pointed ? 'ring-1 ring-foreground/70' : ''}`}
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
