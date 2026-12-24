import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'

import { EmptyState, QueryView } from '@/components/states'
import { SeverityBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { type Alert, api, type Page, type Summary } from '@/lib/api'
import { ago, bps, number } from '@/lib/format'

export function DashboardPage() {
  const summary = useQuery({
    queryKey: ['summary'],
    queryFn: async () => (await api.get<Summary>('/dashboard/summary')).data,
  })
  const alerts = useQuery({
    queryKey: ['alerts', 'recent'],
    queryFn: async () => {
      const params = { status: 'active', limit: 5 }
      return (await api.get<Page<Alert>>('/alerts', { params })).data
    },
  })
  return (
    <>
      <h1 className="text-xl font-semibold">Dashboard</h1>
      <QueryView query={summary}>
        {(data) => (
          <>
            <Kpis data={data} />
            <TopInterfaces rows={data.top_interfaces} />
          </>
        )}
      </QueryView>
      <Card>
        <CardHeader>
          <CardTitle>
            <h2>Alert aktif terbaru</h2>
          </CardTitle>
        </CardHeader>
        <CardContent>
          <QueryView query={alerts}>
            {({ items }) =>
              items.length === 0 ? (
                <EmptyState title="Tidak ada alert aktif" />
              ) : (
                <ul className="divide-y text-sm">
                  {items.map((alert) => (
                    <li key={alert.id} className="flex flex-wrap items-center gap-2 py-2">
                      <SeverityBadge severity={alert.severity} />
                      <Link to={`/devices/${alert.device_id}`} className="hover:underline">
                        {alert.message}
                      </Link>
                      <span className="ml-auto text-muted-foreground">{ago(alert.triggered_at)}</span>
                    </li>
                  ))}
                </ul>
              )
            }
          </QueryView>
        </CardContent>
      </Card>
    </>
  )
}

function Kpis({ data }: { data: Summary }) {
  const { devices, active_alerts: alerts, traffic } = data
  const other = [
    devices.unknown > 0 && `${devices.unknown} belum diketahui`,
    devices.disabled > 0 && `${devices.disabled} nonaktif`,
  ].filter(Boolean)
  return (
    <dl className="grid grid-cols-2 gap-3 lg:grid-cols-4">
      <Kpi label="Perangkat up" value={`${devices.up} / ${devices.total}`} note={other.join(', ')} />
      <Kpi label="Perangkat down" value={number(devices.down)} bad={devices.down > 0} />
      <Kpi
        label="Alert aktif"
        value={number(alerts.critical + alerts.warning + alerts.info)}
        note={`${alerts.critical} kritis, ${alerts.warning} peringatan`}
        bad={alerts.critical > 0}
      />
      <Kpi label="Trafik masuk" value={bps(traffic.rx_bps)} note={`Keluar ${bps(traffic.tx_bps)}`} />
    </dl>
  )
}

function Kpi({
  label,
  value,
  note,
  bad = false,
}: {
  label: string
  value: string
  note?: string
  bad?: boolean
}) {
  return (
    <div className="rounded-xl bg-card p-4 ring-1 ring-foreground/10">
      <dt className="text-sm text-muted-foreground">{label}</dt>
      <dd className={`mt-1 text-2xl font-semibold ${bad ? 'text-red-700' : ''}`}>{value}</dd>
      {note && <dd className="mt-1 text-xs text-muted-foreground">{note}</dd>}
    </div>
  )
}

function TopInterfaces({ rows }: { rows: Summary['top_interfaces'] }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Interface paling sibuk</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        {rows.length === 0 ? (
          <EmptyState title="Tidak ada data trafik terkini">
            Data muncul setelah perangkat yang up dipoll dua kali.
          </EmptyState>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Interface</TableHead>
                <TableHead className="text-right">RX</TableHead>
                <TableHead className="text-right">TX</TableHead>
                <TableHead className="w-2/5">Utilisasi</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((row) => (
                <TableRow key={row.interface_id}>
                  <TableCell>
                    <Link to={`/devices/${row.device_id}`} className="hover:underline">
                      {row.device_name} {row.if_name ?? `#${row.if_index}`}
                    </Link>
                    {row.if_alias && (
                      <span className="block text-xs text-muted-foreground">{row.if_alias}</span>
                    )}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">{bps(row.rx_bps)}</TableCell>
                  <TableCell className="text-right tabular-nums">{bps(row.tx_bps)}</TableCell>
                  <TableCell>
                    <div className="flex items-center gap-2">
                      <div className="h-2 flex-1 overflow-hidden rounded-full bg-muted" aria-hidden>
                        <div
                          className="h-full rounded-full bg-chart-1"
                          style={{ width: `${Math.min(row.utilization_percent, 100)}%` }}
                        />
                      </div>
                      <span className="w-14 text-right tabular-nums">
                        {number(row.utilization_percent, 1)}%
                      </span>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  )
}
