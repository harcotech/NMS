import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { format } from 'date-fns'
import { useState } from 'react'
import {
  CartesianGrid,
  Legend,
  Line,
  LineChart,
  type DotItemDotProps,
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
import { api, type Bucket, type Interface, type InterfacePoint, type Series } from '@/lib/api'
import { bps, dateTime, number } from '@/lib/format'
import { type ChartPoint, chartPoints, isolated, timeTicks } from '@/lib/series'

const RANGES: { label: string; hours: number; bucket: Bucket; axis: string }[] = [
  { label: '1 jam', hours: 1, bucket: '1m', axis: 'HH:mm' },
  { label: '6 jam', hours: 6, bucket: '1m', axis: 'HH:mm' },
  { label: '24 jam', hours: 24, bucket: '5m', axis: 'HH:mm' },
  { label: '7 hari', hours: 168, bucket: '1h', axis: 'd/M' },
]

export function TrafficChart({
  iface,
  pollIntervalSec,
}: {
  iface: Interface
  pollIntervalSec: number
}) {
  const [selected, setSelected] = useState(0)
  const [asTable, setAsTable] = useState(false)
  const range = RANGES[selected] ?? RANGES[0]!
  const query = useQuery({
    queryKey: ['device', iface.device_id, 'traffic', iface.id, range.hours],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const to = Date.now()
      const params = {
        from: new Date(to - range.hours * 3_600_000).toISOString(),
        to: new Date(to).toISOString(),
        bucket: range.bucket,
      }
      const url = `/interfaces/${iface.id}/metrics`
      return (await api.get<Series<InterfacePoint>>(url, { params })).data
    },
  })

  return (
    <Card>
      <CardHeader>
        <CardTitle>Trafik {iface.if_name ?? iface.if_descr ?? `#${iface.if_index}`}</CardTitle>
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
      <CardContent className={query.isPlaceholderData ? 'opacity-50' : undefined}>
        <QueryView query={query} loading={<Skeleton className="h-64 w-full" />}>
          {(series) => {
            if (!series.points.some((p) => p.rx_bps != null || p.tx_bps != null)) {
              return (
                <EmptyState title="Belum ada data trafik di rentang ini">
                  Laju dihitung dari dua polling berturut-turut.
                </EmptyState>
              )
            }
            return asTable ? (
              <SeriesTable points={series.points} />
            ) : (
              <Chart
                points={chartPoints(series, pollIntervalSec)}
                domain={[Date.parse(series.from), Date.parse(series.to)]}
                axis={range.axis}
              />
            )
          }}
        </QueryView>
      </CardContent>
    </Card>
  )
}

function Chart({
  points,
  domain,
  axis,
}: {
  points: ChartPoint[]
  domain: [number, number]
  axis: string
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
            tickFormatter={(time: number) => format(time, axis)}
            tick={tick}
            tickLine={false}
            axisLine={false}
            minTickGap={40}
          />
          <YAxis
            width={76}
            tickFormatter={(value: number) => bps(value)}
            tick={tick}
            tickLine={false}
            axisLine={false}
          />
          <Tooltip
            itemSorter={(item) => (item.dataKey === 'rx' ? 0 : 1)}
            isAnimationActive={false}
            labelFormatter={(time) => dateTime(Number(time))}
            formatter={(value) => bps(value == null ? null : Number(value))}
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
          <Line {...line} dataKey="rx" name="Masuk (RX)" stroke="var(--chart-1)" dot={dot('rx', 'var(--chart-1)')} />
          <Line {...line} dataKey="tx" name="Keluar (TX)" stroke="var(--chart-2)" dot={dot('tx', 'var(--chart-2)')} />
        </LineChart>
      </ResponsiveContainer>
    </div>
  )
}

function SeriesTable({ points }: { points: InterfacePoint[] }) {
  return (
    <div className="max-h-64 overflow-y-auto">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Waktu</TableHead>
            <TableHead className="text-right">RX</TableHead>
            <TableHead className="text-right">TX</TableHead>
            <TableHead className="text-right">Error</TableHead>
            <TableHead className="text-right">Discard</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody className="tabular-nums">
          {points.toReversed().map((point) => (
            <TableRow key={point.at}>
              <TableCell>{dateTime(point.at)}</TableCell>
              <TableCell className="text-right">{bps(point.rx_bps)}</TableCell>
              <TableCell className="text-right">{bps(point.tx_bps)}</TableCell>
              <TableCell className="text-right">{number(point.errors ?? 0)}</TableCell>
              <TableCell className="text-right">{number(point.discards ?? 0)}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </div>
  )
}
