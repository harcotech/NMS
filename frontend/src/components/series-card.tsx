import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { lazy, type ReactNode, Suspense, useMemo, useState } from 'react'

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
import { api, type Bucket, type Series } from '@/lib/api'
import { dateTime } from '@/lib/format'
import { chartPoints } from '@/lib/series'
import { type Limit, type Look, type Palette, seriesOption } from '@/lib/series-option'

const EChart = lazy(() => import('@/components/echart'))

const RANGES: { label: string; hours: number; bucket: Bucket }[] = [
  { label: '1 jam', hours: 1, bucket: '1m' },
  { label: '6 jam', hours: 6, bucket: '1m' },
  { label: '24 jam', hours: 24, bucket: '5m' },
  { label: '7 hari', hours: 168, bucket: '1h' },
]

/** Satu grafik RX dan TX dengan pilihan rentang dan tabel. `pick`, `look`, dan `limits` harus tetap antar-render. */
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
  children,
}: {
  title: string
  url: string
  queryKey: readonly unknown[]
  pollIntervalSec: number
  pick: (point: T) => { rx: number | null; tx: number | null }
  look: Look
  columns: { label: string; value: (point: T) => string }[]
  empty: ReactNode
  limits?: (data: S) => Limit[]
  children?: (data: S) => ReactNode
}) {
  const [selected, setSelected] = useState(0)
  const [asTable, setAsTable] = useState(false)
  const range = RANGES[selected] ?? RANGES[0]!
  const query = useQuery({
    queryKey: [...queryKey, range.hours],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const to = Date.now()
      const params = {
        from: new Date(to - range.hours * 3_600_000).toISOString(),
        to: new Date(to).toISOString(),
        bucket: range.bucket,
      }
      return (await api.get<S>(url, { params })).data
    },
  })
  const chart = (series: S) => {
    const values = series.points.map(pick)
    if (!values.some((p) => p.rx != null || p.tx != null)) {
      return <EmptyState title="Belum ada data di rentang ini">{empty}</EmptyState>
    }
    if (asTable) return <SeriesTable points={series.points} columns={columns} />
    return (
      <Chart
        key={range.hours}
        title={title}
        series={series}
        pollIntervalSec={pollIntervalSec}
        pick={pick}
        days={range.hours > 24}
        look={look}
        limits={limits}
      />
    )
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
        <CardAction className="flex flex-wrap justify-end gap-1">
          <div role="group" aria-label="Rentang waktu" className="flex gap-1">
            {RANGES.map(({ label }, index) => (
              <Button
                key={label}
                size="sm"
                variant={index === selected ? 'secondary' : 'ghost'}
                aria-pressed={index === selected}
                onClick={() => setSelected(index)}
              >
                {label}
              </Button>
            ))}
          </div>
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
      <CardContent>
        <QueryView query={query} loading={<Skeleton className="h-80 w-full" />}>
          {(series) => (
            <div className="space-y-4">
              {children?.(series)}
              <div className={query.isPlaceholderData ? 'opacity-50' : undefined}>{chart(series)}</div>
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
}: {
  title: string
  series: S
  pollIntervalSec: number
  pick: (point: T) => { rx: number | null; tx: number | null }
  days: boolean
  look: Look
  limits: ((data: S) => Limit[]) | undefined
}) {
  // Opsi hanya dikirim ulang bila datanya berubah, supaya tooltip yang sedang dibaca tidak terganggu.
  const build = useMemo(() => {
    const points = chartPoints(series, pollIntervalSec, pick)
    const domain: [number, number] = [Date.parse(series.from), Date.parse(series.to)]
    return (palette: Palette) =>
      seriesOption({ points, domain, days, look, limits: limits?.(series) ?? [], palette })
  }, [series, pollIntervalSec, pick, days, look, limits])
  return (
    <Suspense fallback={<Skeleton className="h-80 w-full" />}>
      <EChart build={build} label={`Grafik ${title}. Angkanya tersedia lewat tombol Tabel.`} className="h-80 w-full" />
    </Suspense>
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
