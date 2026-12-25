import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'
import {
  CartesianGrid,
  Legend,
  Line,
  LineChart,
  type DotItemDotProps,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'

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
import { axisTime, dateTime, stamp } from '@/lib/format'
import { type ChartPoint, chartPoints, isolated, timeTicks } from '@/lib/series'

const RANGES: { label: string; hours: number; bucket: Bucket }[] = [
  { label: '1 jam', hours: 1, bucket: '1m' },
  { label: '6 jam', hours: 6, bucket: '1m' },
  { label: '24 jam', hours: 24, bucket: '5m' },
  { label: '7 hari', hours: 168, bucket: '1h' },
]

export interface Limit {
  value: number
  label: string
  color: string
}

interface Look {
  names: { rx: string; tx: string }
  format: (value: number | null) => string
  /** Untuk nilai seperti dBm, yang tidak dimulai dari nol. */
  floating?: boolean
}

/** Satu grafik RX dan TX dengan pilihan rentang dan tabel. */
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
    const points = chartPoints(series, pollIntervalSec, pick)
    if (!points.some((p) => p.rx != null || p.tx != null)) {
      return <EmptyState title="Belum ada data di rentang ini">{empty}</EmptyState>
    }
    if (asTable) return <SeriesTable points={series.points} columns={columns} />
    return (
      <Chart
        points={points}
        domain={[Date.parse(series.from), Date.parse(series.to)]}
        days={range.hours > 24}
        look={look}
        limits={limits?.(series) ?? []}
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
        <QueryView query={query} loading={<Skeleton className="h-64 w-full" />}>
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

function Chart({
  points,
  domain,
  days,
  look,
  limits,
}: {
  points: ChartPoint[]
  domain: [number, number]
  days: boolean
  look: Look
  limits: Limit[]
}) {
  const line = {
    type: 'linear',
    strokeWidth: 2,
    activeDot: { r: 4 },
    isAnimationActive: false,
  } as const
  const dot = (key: 'rx' | 'tx', color: string) => (props: DotItemDotProps) =>
    isolated(points, props.index, key) ? (
      <circle key={props.index} cx={props.cx} cy={props.cy} r={4} fill={color} />
    ) : null
  const tick = { fill: 'var(--muted-foreground)', fontSize: 12 }
  return (
    <div className="h-64 w-full text-sm">
      <ResponsiveContainer>
        <LineChart data={points} margin={{ top: 0, right: 24, bottom: 0, left: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border)" />
          <XAxis
            dataKey="time"
            type="number"
            scale="time"
            domain={domain}
            ticks={timeTicks(domain)}
            allowDataOverflow
            tickFormatter={(time: number) => axisTime(time, days)}
            tick={tick}
            tickLine={false}
            axisLine={false}
            minTickGap={40}
          />
          <YAxis
            width={76}
            domain={look.floating ? [(min: number) => Math.floor(min - 1), (max: number) => Math.ceil(max + 1)] : undefined}
            tickFormatter={(value: number) => look.format(value)}
            tick={tick}
            tickLine={false}
            axisLine={false}
          />
          <Tooltip
            itemSorter={(item) => (item.dataKey === 'rx' ? 0 : 1)}
            isAnimationActive={false}
            labelFormatter={(time) => stamp(Number(time))}
            formatter={(value) => look.format(value == null ? null : Number(value))}
            itemStyle={{ color: 'var(--foreground)' }}
            contentStyle={{
              borderRadius: 8,
              borderColor: 'var(--border)',
              background: 'var(--popover)',
            }}
          />
          <Legend
            verticalAlign="top"
            align="left"
            itemSorter={null}
            wrapperStyle={{ paddingBottom: 12 }}
            iconType="plainline"
            formatter={(name: string) => <span className="text-foreground">{name}</span>}
          />
          {limits.map(({ value, label, color }) => (
            <ReferenceLine
              key={label}
              y={value}
              stroke={color}
              strokeDasharray="5 4"
              ifOverflow="extendDomain"
              label={{ value: label, position: 'insideBottomRight', fill: 'var(--foreground)', fontSize: 11 }}
            />
          ))}
          <Line {...line} dataKey="rx" name={look.names.rx} stroke="var(--chart-1)" dot={dot('rx', 'var(--chart-1)')} />
          <Line {...line} dataKey="tx" name={look.names.tx} stroke="var(--chart-2)" dot={dot('tx', 'var(--chart-2)')} />
        </LineChart>
      </ResponsiveContainer>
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
