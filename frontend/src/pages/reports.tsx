import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { format, startOfMonth, subDays, subMonths } from 'date-fns'
import { Download } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { SelectField } from '@/components/fields'
import { EmptyState, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type AvailabilityReport } from '@/lib/api'
import { download, toCsv } from '@/lib/csv'
import { dateTime, number } from '@/lib/format'

const PERIODS = [
  { value: 'day', label: '24 jam terakhir' },
  { value: 'week', label: '7 hari terakhir' },
  { value: 'month', label: 'Bulan ini' },
  { value: 'last-month', label: 'Bulan lalu' },
] as const
type Period = (typeof PERIODS)[number]['value']

function range(period: Period): { from: Date; to: Date } {
  const now = new Date()
  switch (period) {
    case 'day':
      return { from: subDays(now, 1), to: now }
    case 'week':
      return { from: subDays(now, 7), to: now }
    case 'month':
      return { from: startOfMonth(now), to: now }
    case 'last-month':
      return { from: startOfMonth(subMonths(now, 1)), to: startOfMonth(now) }
  }
}

function save({ from, to, items }: AvailabilityReport) {
  const header = [
    'Perangkat',
    'Alamat',
    'Ketersediaan (%)',
    'Gangguan',
    'Jumlah polling',
    'Data sejak',
    'Rata-rata respons (ms)',
  ]
  const rows = items.map((item) => [
    item.device_name,
    item.hostname_or_ip,
    item.availability_percent == null ? null : Number(item.availability_percent.toFixed(3)),
    item.outages,
    item.samples,
    item.first_sample_at && format(item.first_sample_at, 'yyyy-MM-dd HH:mm'),
    item.rtt_ms == null ? null : Number(item.rtt_ms.toFixed(1)),
  ])
  const day = (date: string) => format(date, 'yyyyMMdd')
  download(`ketersediaan-${day(from)}-${day(to)}.csv`, toCsv([header, ...rows]))
}

export function ReportsPage() {
  const [period, setPeriod] = useState<Period>('month')
  const query = useQuery({
    queryKey: ['report', period],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const { from, to } = range(period)
      const params = { from: from.toISOString(), to: to.toISOString() }
      return (await api.get<AvailabilityReport>('/reports/availability', { params })).data
    },
  })
  const report = query.isPlaceholderData ? undefined : query.data
  return (
    <>
      <h1 className="text-2xl font-semibold tracking-tight">Laporan ketersediaan</h1>
      <div className="flex flex-wrap items-center gap-2">
        <SelectField
          label="Periode"
          hideLabel
          value={period}
          options={PERIODS}
          onChange={setPeriod}
        />
        <Button
          variant="outline"
          disabled={!report?.items.length}
          onClick={() => report && save(report)}
        >
          <Download aria-hidden /> Unduh CSV
        </Button>
      </div>
      <p className="text-sm text-muted-foreground">
        Persentase polling yang dijawab perangkat. Data yang melewati masa simpan (bawaan 30 hari) tidak
        ikut dihitung; lihat kolom Data sejak.
      </p>
      <Card className={`py-0 ${query.isPlaceholderData ? 'opacity-50' : ''}`}>
        <QueryView query={query}>
          {({ items }) =>
            items.length === 0 ? (
              <EmptyState title="Belum ada perangkat" />
            ) : (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Perangkat</TableHead>
                    <TableHead className="text-right">Ketersediaan</TableHead>
                    <TableHead className="text-right">Gangguan</TableHead>
                    <TableHead className="text-right">Polling</TableHead>
                    <TableHead className="text-right">Respons</TableHead>
                    <TableHead>Data sejak</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody className="tabular-nums">
                  {items.map((item) => (
                    <TableRow key={item.device_id}>
                      <TableCell>
                        <Link to={`/devices/${item.device_id}`} className="font-medium hover:underline">
                          {item.device_name}
                        </Link>
                        <span className="block text-xs text-muted-foreground">
                          {item.hostname_or_ip}
                        </span>
                      </TableCell>
                      <TableCell className="text-right">
                        {item.availability_percent == null
                          ? '-'
                          : `${number(item.availability_percent, 3)}%`}
                      </TableCell>
                      <TableCell className="text-right">{number(item.outages)}</TableCell>
                      <TableCell className="text-right">{number(item.samples)}</TableCell>
                      <TableCell className="text-right">
                        {item.rtt_ms == null ? '-' : `${number(item.rtt_ms, 1)} ms`}
                      </TableCell>
                      <TableCell>{dateTime(item.first_sample_at)}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )
          }
        </QueryView>
      </Card>
    </>
  )
}
