import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { ImageDown } from 'lucide-react'
import { lazy, type ReactNode, type Ref, Suspense, useMemo, useRef, useState } from 'react'

import type { ChartHandle } from '@/components/echart'
import { EmptyState, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card, CardAction, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import type { Series } from '@/lib/api'
import { save } from '@/lib/csv'
import { dateTime, sortable } from '@/lib/format'
import { chartPoints, type Picked, stats } from '@/lib/series'
import { type Limit, type Look, type Palette, seriesOption } from '@/lib/series-option'
import { seriesQuery } from '@/lib/series-query'
import { BUCKET_LABEL, type TimeControl } from '@/lib/time-range'

const EChart = lazy(() => import('@/components/echart'))

/** Satu grafik RX dan TX dengan ringkasan dan tabel. Rentangnya dari `TimeBar`. `pick`, `look`, `limits`, dan `outages` harus tetap antar-render. */
export function SeriesCard<T extends { at: string }, S extends Series<T>>({
  title,
  url,
  queryKey,
  pollIntervalSec,
  pick,
  look,
  columns,
  empty,
  limits,
  outages,
  note,
  children,
  time,
  mirrorable = false,
  compact = false,
}: {
  title: string
  url: string
  queryKey: readonly unknown[]
  pollIntervalSec: number
  pick: (point: T) => Picked
  look: Look
  columns: { label: string; value: (point: T) => string }[]
  empty: ReactNode
  limits?: (data: S) => Limit[]
  outages?: (data: S) => [number, number][]
  /** Keterangan kecil di bawah ringkasan. */
  note?: string
  children?: (data: S) => ReactNode
  time: TimeControl
  /** Sediakan tampilan RX di atas dan TX di bawah garis nol. */
  mirrorable?: boolean
  /** Lebih pendek dan tanpa slider zoom, untuk panel dashboard. */
  compact?: boolean
}) {
  const { range } = time
  const handle = useRef<ChartHandle>(null)
  const [mirror, setMirror] = useState(false)
  const [asTable, setAsTable] = useState(false)
  const height = compact ? 'h-64' : 'h-80'
  const query = useQuery({ ...seriesQuery<S>(url, queryKey, range), placeholderData: keepPreviousData })
  const savePng = () => {
    const url = handle.current?.png()
    const name = title.replaceAll(/[^\w.-]+/g, '-').replaceAll(/^-|-$/g, '')
    if (url) save(`${name}-${sortable(Date.now()).replaceAll(/\D/g, '')}.png`, url)
  }
  const chart = (series: S) => {
    const values = series.points.map(pick)
    if (!values.some((p) => p.rx != null || p.tx != null)) {
      return <EmptyState title="Belum ada data di rentang ini">{empty}</EmptyState>
    }
    if (asTable) return <SeriesTable points={series.points} columns={columns} />
    return (
      <>
        <Chart
          key={range.hours}
          ref={handle}
          title={title}
          series={series}
          pollIntervalSec={pollIntervalSec}
          pick={pick}
          days={range.hours > 24}
          look={look}
          limits={limits}
          outages={outages}
          mirror={mirror}
          compact={compact}
          resets={time.resets}
        />
        <Summary values={values} look={look} bucket={BUCKET_LABEL[series.bucket]} shaded={outages !== undefined} note={note} compact={compact} />
      </>
    )
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
        <CardAction className="flex flex-wrap justify-end gap-1">
          {mirrorable && !asTable && (
            <Button
              size="sm"
              variant={mirror ? 'secondary' : 'outline'}
              aria-pressed={mirror}
              title="RX di atas, TX di bawah garis nol"
              onClick={() => setMirror(!mirror)}
            >
              Cermin
            </Button>
          )}
          {!asTable && (
            <Button size="sm" variant="outline" title="Simpan grafik sebagai gambar" onClick={savePng}>
              <ImageDown aria-hidden /> PNG
            </Button>
          )}
          <Button
            size="sm"
            variant="outline"
            aria-pressed={asTable}
            onClick={() => setAsTable(!asTable)}
          >
            Tabel
          </Button>
        </CardAction>
      </CardHeader>
      <CardContent className={compact ? 'flex flex-1 flex-col' : undefined}>
        <QueryView query={query} loading={<Skeleton className={`${height} w-full`} />}>
          {(series) => (
            <div className={compact ? 'flex flex-1 flex-col gap-4' : 'space-y-4'}>
              {children?.(series)}
              <div
                className={`${compact ? 'flex flex-1 flex-col' : ''} ${query.isPlaceholderData ? 'opacity-50' : ''}`}
              >
                {chart(series)}
              </div>
            </div>
          )}
        </QueryView>
      </CardContent>
    </Card>
  )
}

function Chart<T extends { at: string }, S extends Series<T>>({
  title,
  series,
  pollIntervalSec,
  pick,
  days,
  look,
  limits,
  outages,
  mirror,
  compact,
  resets,
  ref,
}: {
  title: string
  series: S
  pollIntervalSec: number
  pick: (point: T) => Picked
  days: boolean
  look: Look
  limits: ((data: S) => Limit[]) | undefined
  outages: ((data: S) => [number, number][]) | undefined
  mirror: boolean
  compact: boolean
  resets: number
  ref: Ref<ChartHandle>
}) {
  // Di dashboard grafiknya ikut meninggi bila panel di sebelahnya lebih tinggi.
  const className = compact ? 'w-full shrink-0 grow basis-64' : 'h-80 w-full'
  // Opsi hanya dikirim ulang bila datanya berubah, supaya tooltip yang sedang dibaca tidak terganggu.
  const build = useMemo(() => {
    const points = chartPoints(series, pollIntervalSec, pick)
    const domain: [number, number] = [Date.parse(series.from), Date.parse(series.to)]
    return (palette: Palette) =>
      seriesOption({
        points,
        domain,
        days,
        look,
        limits: limits?.(series) ?? [],
        outages: outages?.(series) ?? [],
        palette,
        mirror,
        compact,
      })
  }, [series, pollIntervalSec, pick, days, look, limits, outages, mirror, compact])
  return (
    <Suspense fallback={<Skeleton className={className} />}>
      <EChart
        ref={ref}
        build={build}
        resets={resets}
        label={`Grafik ${title}. Angkanya tersedia lewat tombol Tabel.`}
        className={className}
      />
    </Suspense>
  )
}

function Summary({
  values,
  look,
  bucket,
  shaded,
  note,
  compact,
}: {
  values: Picked[]
  look: Look
  bucket: string
  shaded: boolean
  note: string | undefined
  compact: boolean
}) {
  // Di panel dashboard yang sempit, seperti layar HP, Min dan Maks mengalah supaya tabelnya tidak terpotong.
  const extra = compact ? 'hidden @md:table-cell' : ''
  const rows = [
    { name: look.names.rx, color: 'bg-chart-1', data: stats(values.map((v) => v.rx), values.map((v) => v.rxMin)) },
    ...(look.names.tx === undefined
      ? []
      : [{ name: look.names.tx, color: 'bg-chart-2', data: stats(values.map((v) => v.tx)) }]),
  ]
  return (
    <div className="@container mt-2 space-y-1">
      <Table className="[&_td]:py-1 [&_th]:h-8">
        <TableHeader>
          <TableRow>
            <TableHead>Seri</TableHead>
            <TableHead className={`text-right ${extra}`}>Min</TableHead>
            <TableHead className="text-right">Rata-rata</TableHead>
            <TableHead className={`text-right ${extra}`}>Maks</TableHead>
            <TableHead className="text-right">Terakhir</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody className="tabular-nums">
          {rows.map(({ name, color, data }) => (
            <TableRow key={name}>
              <TableCell>
                <span className={`mr-2 inline-block h-1 w-4 rounded align-middle ${color}`} aria-hidden />
                {name}
              </TableCell>
              {[data.min, data.avg, data.max, data.last].map((value, index) => (
                <TableCell key={index} className={`text-right ${index % 2 === 0 ? extra : ''}`}>
                  {look.format(value)}
                </TableCell>
              ))}
            </TableRow>
          ))}
        </TableBody>
      </Table>
      <p className="text-xs text-muted-foreground">
        Untuk seluruh rentang, dari rata-rata tiap {bucket}.
        {shaded && ' Arsiran merah: ada pemeriksaan yang gagal.'}
        {note && ` ${note}`}
      </p>
    </div>
  )
}

function SeriesTable<T extends { at: string }>({
  points,
  columns,
}: {
  points: T[]
  columns: { label: string; value: (point: T) => string }[]
}) {
  return (
    <div className="max-h-64 overflow-y-auto">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Waktu</TableHead>
            {columns.map(({ label }) => (
              <TableHead key={label} className="text-right">
                {label}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody className="tabular-nums">
          {points.toReversed().map((point) => (
            <TableRow key={point.at}>
              <TableCell>{dateTime(point.at)}</TableCell>
              {columns.map(({ label, value }) => (
                <TableCell key={label} className="text-right">
                  {value(point)}
                </TableCell>
              ))}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </div>
  )
}
