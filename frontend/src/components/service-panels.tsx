import { keepPreviousData, useQuery, type UseQueryResult } from '@tanstack/react-query'
import { Globe } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useMemo, useState } from 'react'
import { Link } from 'react-router'

import { type StateLabels, StateTimeline } from '@/components/state-timeline'
import { EmptyState, QueryView } from '@/components/states'
import { ServiceBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card, CardAction, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import type { BoardService, ServiceBoard } from '@/lib/api'
import { ago, latency, number } from '@/lib/format'
import { BUCKET_MS, chartPoints, stats } from '@/lib/series'
import { type Palette, linesOption } from '@/lib/series-option'
import { seriesQuery } from '@/lib/series-query'
import { checkSpans, percent, tally } from '@/lib/services'
import type { TimeControl, TimeRange } from '@/lib/time-range'

const EChart = lazy(() => import('@/components/echart'))

const QUERY_KEY = ['service-board']
/** Min dan Maks mengalah di layar HP supaya nama layanannya terbaca. */
const WIDE_ONLY = 'hidden @md:table-cell'
const SHOWN = 10
/** Sebanyak warna di `Palette.lines`. Lebih dari ini garisnya sulit dibedakan. */
const MAX_LINES = 6

/** Ikut meninggi bila panel di sebelahnya lebih tinggi. */
const CHART = 'w-full shrink-0 grow basis-64'

const LABELS: StateLabels = {
  up: 'Semua berhasil',
  degraded: 'Sebagian gagal',
  down: 'Semua gagal',
  unknown: 'Tanpa pemeriksaan',
}

/** Semua layanan aktif. Kedua panelnya memakai satu permintaan yang sama. */
function useBoard(range: TimeRange) {
  return useQuery({
    ...seriesQuery<ServiceBoard>('/dashboard/services', QUERY_KEY, range),
    placeholderData: keepPreviousData,
    // Perubahan status memuat ulang lewat WebSocket; ini menambahkan pemeriksaan terbaru.
    refetchInterval: range.hours > 24 ? 300_000 : 30_000,
  })
}

export function ServiceStatus({ range }: { range: TimeRange }) {
  const query = useBoard(range)
  if (query.data?.total === 0) {
    return (
      <Panel title="Layanan">
        <EmptyState icon={Globe} title="Belum ada layanan yang dipantau">
          Tambahkan website, port, atau ping di halaman{' '}
          <Link to="/services" className="underline">
            Layanan
          </Link>
          .
        </EmptyState>
      </Panel>
    )
  }
  return (
    <Panel title="Status layanan" query={query}>
      {(board) => <Status board={board} />}
    </Panel>
  )
}

function Panel(props: { title: string; action?: ReactNode } & (
  | { query?: undefined; children: ReactNode }
  | { query: UseQueryResult<ServiceBoard>; children: (board: ServiceBoard) => ReactNode }
)) {
  return (
    <Card className="min-w-0">
      <CardHeader>
        <CardTitle>
          <h2>{props.title}</h2>
        </CardTitle>
        {props.action && <CardAction>{props.action}</CardAction>}
      </CardHeader>
      <CardContent className={`flex flex-1 flex-col ${props.query?.isPlaceholderData ? 'opacity-50' : ''}`}>
        {props.query ? <QueryView query={props.query}>{props.children}</QueryView> : props.children}
      </CardContent>
    </Card>
  )
}

function Status({ board }: { board: ServiceBoard }) {
  const from = Date.parse(board.from)
  const to = Date.parse(board.to)
  const rows = board.services.slice(0, SHOWN).map((service) => {
    const { checks, failures, uptime } = tally(service.points)
    return {
      id: service.id,
      name: service.name,
      to: `/services/${service.id}`,
      list: checkSpans(service, BUCKET_MS[board.bucket], from, to),
      label: checks === 0 ? 'belum ada pemeriksaan' : `${number(failures)} dari ${number(checks)} pemeriksaan gagal`,
      aside: (
        <span className="flex items-center justify-end gap-3">
          {service.timed && service.status === 'up' && (
            <span className="text-sm font-semibold text-foreground" title="Waktu respons terakhir">
              {latency(service.last_latency_ms)}
            </span>
          )}
          <span title="Pemeriksaan yang berhasil di rentang ini">{percent(uptime)}</span>
          <ServiceBadge service={{ ...service, enabled: true }} />
        </span>
      ),
      detail: service.status !== 'up' && service.last_error && (
        <p className="wrap-anywhere text-red-700 dark:text-red-300">
          {service.last_error}
          {service.status === 'down' && <span className="text-muted-foreground"> ({ago(service.status_since)})</span>}
        </p>
      ),
    }
  })
  return (
    <StateTimeline
      rows={rows}
      from={from}
      to={to}
      labels={LABELS}
      more={
        board.total > SHOWN && (
          <Link to="/services" className="hover:underline">
            Lihat semua {number(board.total)} layanan
          </Link>
        )
      }
    />
  )
}

export function ServiceLatency({ time }: { time: TimeControl }) {
  const query = useBoard(time.range)
  const [only, setOnly] = useState<string>()
  // Tanpa layanan, `ServiceStatus` sudah menjelaskan cara membuatnya.
  if (query.data?.total === 0) return null
  return (
    <Panel
      title="Waktu respons layanan"
      query={query}
      action={
        only !== undefined && (
          <Button size="sm" variant="outline" onClick={() => setOnly(undefined)}>
            Tampilkan semua
          </Button>
        )
      }
    >
      {(board) => <Lines board={board} time={time} only={only} onOnly={setOnly} />}
    </Panel>
  )
}

/** Menurut nama, bukan status, supaya warna tiap layanan tidak berganti saat ada yang down. */
function timed(services: BoardService[]): BoardService[] {
  return services
    .filter((service) => service.timed)
    .toSorted((a, b) => a.name.localeCompare(b.name, 'id'))
}

function Lines({
  board,
  time,
  only,
  onOnly,
}: {
  board: ServiceBoard
  time: TimeControl
  only: string | undefined
  onOnly: (id: string | undefined) => void
}) {
  const services = useMemo(() => timed(board.services), [board])
  // Layanan yang dipilih bisa saja sudah dihapus.
  const picked = services.some(({ id }) => id === only) ? only : undefined
  const build = useMemo(() => {
    const lines = services
      .map((service, slot) => ({
        id: service.id,
        name: service.name,
        slot: slot < MAX_LINES ? slot : undefined,
        points: chartPoints({ bucket: board.bucket, points: service.points }, service.interval_sec, (point) => ({
          rx: point.latency_ms,
          tx: null,
        })),
      }))
      .filter(({ id, slot }) => (picked === undefined ? slot !== undefined : id === picked))
    const domain: [number, number] = [Date.parse(board.from), Date.parse(board.to)]
    return (palette: Palette) =>
      linesOption({ lines, domain, days: time.range.hours > 24, format: latency, palette })
  }, [services, board, picked, time.range.hours])
  if (services.length === 0) {
    return (
      <EmptyState title="Belum ada waktu respons">
        Netwatch jenis ini hanya melaporkan berhasil atau gagal, tanpa waktu respons.
      </EmptyState>
    )
  }
  return (
    <>
      <Suspense fallback={<Skeleton className={CHART} />}>
        <EChart
          key={time.range.hours}
          build={build}
          resets={time.resets}
          label="Grafik waktu respons layanan. Ringkasannya ada di tabel di bawahnya."
          className={CHART}
        />
      </Suspense>
      <div className="@container mt-2 max-h-48 overflow-y-auto">
        <Table className="[&_td]:py-1 [&_th]:h-8">
          <TableHeader>
            <TableRow>
              <TableHead className="w-full">Layanan</TableHead>
              <TableHead className={`text-right ${WIDE_ONLY}`}>Min</TableHead>
              <TableHead className="text-right">Rata-rata</TableHead>
              <TableHead className={`text-right ${WIDE_ONLY}`}>Maks</TableHead>
              <TableHead className="text-right">Terakhir</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody className="tabular-nums">
            {services.map(({ id, name, points }, slot) => {
              const { min, avg, max, last } = stats(points.map((point) => point.latency_ms))
              const shown = picked === undefined ? slot < MAX_LINES : id === picked
              const color = slot < MAX_LINES ? `var(--chart-${slot + 1})` : 'var(--foreground)'
              return (
                <TableRow key={id} className={shown ? undefined : 'text-muted-foreground'}>
                  <TableCell className="max-w-0">
                    <button
                      type="button"
                      aria-pressed={id === picked}
                      title={id === picked ? 'Tampilkan semua' : `Tampilkan ${name} saja`}
                      className="flex w-full items-center gap-2 text-left hover:underline"
                      onClick={() => onOnly(id === picked ? undefined : id)}
                    >
                      <span
                        className="h-1 w-4 shrink-0 rounded"
                        style={{ background: shown ? color : 'var(--border)' }}
                        aria-hidden
                      />
                      <span className="truncate">{name}</span>
                    </button>
                  </TableCell>
                  {[min, avg, max, last].map((value, index) => (
                    <TableCell key={index} className={`text-right ${index % 2 === 0 ? WIDE_ONLY : ''}`}>
                      {latency(value)}
                    </TableCell>
                  ))}
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </div>
      <p className="mt-2 text-xs text-muted-foreground">
        {services.length > MAX_LINES
          ? `Grafik memuat ${MAX_LINES} layanan pertama. Klik nama untuk melihat satu layanan saja.`
          : 'Klik nama untuk melihat satu layanan saja.'}
      </p>
    </>
  )
}
