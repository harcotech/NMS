import { useQuery } from '@tanstack/react-query'
import { type PointerEvent, useMemo, useState } from 'react'
import { Link } from 'react-router'

import { QueryView } from '@/components/states'
import { PathBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type LinkHistory, type NetworkLink } from '@/lib/api'
import { axisTime, duration, stamp } from '@/lib/format'
import { mostTroubled, type Span, spanAt, spans, trouble } from '@/lib/timeline'

const MAX_ROWS = 15
const COLUMNS = 'sm:grid-cols-[9rem_1fr_9rem] lg:grid-cols-[15rem_1fr_13rem]'
const TICKS = [0, 0.25, 0.5, 0.75, 1]
/** Lebar terkecil gangguan, supaya yang hanya beberapa detik tetap terlihat. */
const MIN_PX = 3

/** Makin parah makin tinggi, jadi status tidak hanya dibedakan warna. */
const BAND: Record<NetworkLink['status'], { label: string; look: string }> = {
  up: { label: 'Up', look: 'h-3 bg-[#0ca30c]' },
  degraded: { label: 'Satu sisi down', look: 'h-5 bg-[#d99a00]' },
  down: { label: 'Down', look: 'h-7 bg-[#d03b3b]' },
  unknown: { label: 'Belum diketahui', look: 'h-1.5 bg-slate-400' },
}

interface Pointed {
  id: string
  span: Span
  /** Letak penunjuk, 0 sampai 1. */
  at: number
}

export function LinkTimeline() {
  const query = useQuery({
    queryKey: ['links', 'history'],
    // Perubahan status memuat ulang lewat WebSocket; ini hanya menggeser ujung kanannya.
    refetchInterval: 60_000,
    queryFn: async () => (await api.get<LinkHistory>('/dashboard/link-history')).data,
  })
  // Tanpa jalur, `LinkBoard` sudah menjelaskan cara membuatnya.
  if (query.data?.links.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Riwayat jalur 24 jam</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>{(data) => <Rows data={data} />}</QueryView>
      </CardContent>
    </Card>
  )
}

function Rows({ data }: { data: LinkHistory }) {
  const [pointed, setPointed] = useState<Pointed>()
  const from = Date.parse(data.from)
  const to = Date.parse(data.to)
  const rows = useMemo(
    () =>
      mostTroubled(
        data.links.map(({ id, name, changes }) => ({ id, name, list: spans(changes, from, to) })),
      ),
    [data, from, to],
  )
  return (
    <>
      <ul className="space-y-3 sm:space-y-1">
        {rows.slice(0, MAX_ROWS).map(({ id, name, list }) => {
          const note = trouble(list)
          return (
            <li key={id} className={`grid items-center gap-x-4 ${COLUMNS}`}>
              <Link to={`/links/${id}`} className="font-medium wrap-break-word hover:underline">
                {name}
              </Link>
              <Band
                label={`${name}: ${note}`}
                list={list}
                from={from}
                to={to}
                pointed={pointed?.id === id ? pointed : undefined}
                onPoint={(point) => setPointed(point && { id, ...point })}
              />
              <span className="text-xs text-muted-foreground tabular-nums">{note}</span>
            </li>
          )
        })}
      </ul>
      <div className={`grid gap-x-4 ${COLUMNS}`} aria-hidden>
        <div className="mt-1 flex justify-between text-xs text-muted-foreground tabular-nums sm:col-start-2">
          {TICKS.map((tick) => (
            <span key={tick}>{axisTime(from + tick * (to - from), false)}</span>
          ))}
        </div>
      </div>
      <ul className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
        {Object.values(BAND).map(({ label, look }) => (
          <li key={label} className="flex items-center gap-1.5">
            <span className={`w-3 rounded-xs ${look}`} aria-hidden /> {label}
          </li>
        ))}
        {rows.length > MAX_ROWS && (
          <li className="ml-auto">
            <Link to="/links" className="hover:underline">
              Lihat semua {rows.length} jalur
            </Link>
          </li>
        )}
      </ul>
    </>
  )
}

function Band({
  label,
  list,
  from,
  to,
  pointed,
  onPoint,
}: {
  label: string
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
      className="relative h-8"
      onPointerMove={point}
      onPointerDown={point}
      // Di layar sentuh keterangannya tetap terbuka setelah jari diangkat.
      onPointerLeave={(event) => event.pointerType === 'mouse' && onPoint(undefined)}
    >
      {drawn.map((span) => (
        <span
          key={span.from}
          className={`absolute top-1/2 -translate-y-1/2 rounded-xs ${BAND[span.status].look}`}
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
          <p className="flex items-center gap-2">
            <PathBadge status={pointed.span.status} />
            {duration(pointed.span.to - pointed.span.since)}
          </p>
          <p className="text-muted-foreground tabular-nums">
            {stamp(pointed.span.since)} sampai {pointed.span.to >= to ? 'sekarang' : stamp(pointed.span.to)}
          </p>
        </div>
      )}
    </div>
  )
}
