import { useQuery } from '@tanstack/react-query'
import {
  Activity,
  BellRing,
  Cable,
  CircleCheck,
  type LucideIcon,
  MessageCircleWarning,
  Network,
  Plus,
  ServerCrash,
  Server,
  Zap,
} from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { LinkBoard, PopStatus, SystemStatus, Ticker } from '@/components/noc'
import { DeviceDialog } from '@/components/device-dialog'
import { HealthPanel } from '@/components/health-panel'
import { LinkTimeline } from '@/components/link-timeline'
import { OpticsGauges } from '@/components/optics-gauges'
import { EmptyState, QueryView } from '@/components/states'
import { BAD, SeverityBadge } from '@/components/status'
import { TotalTraffic } from '@/components/total-traffic'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { type Alert, api, type Page, type StatusCounts, type Summary } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { useSummary } from '@/lib/summary'
import { ago, alertUrl, bps, number } from '@/lib/format'

export function DashboardPage() {
  const summary = useSummary()
  const alerts = useQuery({
    queryKey: ['alerts', 'recent'],
    queryFn: async () => {
      const params = { status: 'active', limit: 5 }
      return (await api.get<Page<Alert>>('/alerts', { params })).data
    },
  })
  return (
    <>
      <h1 className="text-2xl font-semibold tracking-tight">Dashboard</h1>
      <QueryView query={summary}>
        {(data) => (
          <>
            <WorkerTrouble system={data.system} />
            <NotificationTrouble data={data.notifications} />
            <Kpis data={data} />
            {data.devices.total === 0 ? (
              <>
                {data.services.total > 0 && <ServiceStatus counts={data.services} />}
                <FirstDevice />
              </>
            ) : (
              <>
                <LinkBoard />
                <LinkTimeline />
                <TotalTraffic />
                <OpticsGauges />
                <HealthPanel />
                <div className="grid items-start gap-5 lg:grid-cols-3">
                  <PopStatus pops={data.pops} />
                  <SystemStatus data={data} />
                  <div className="space-y-5">
                    <StatusCard title="Status perangkat" counts={data.devices} idle="Nonaktif" />
                    {data.services.total > 0 && <ServiceStatus counts={data.services} />}
                  </div>
                </div>
                <TopInterfaces rows={data.top_interfaces} />
              </>
            )}
          </>
        )}
      </QueryView>
      <div className="grid items-start gap-5 lg:grid-cols-2">
        <Ticker />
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
                  <EmptyState icon={CircleCheck} title="Tidak ada alert aktif" />
                ) : (
                  <ul className="divide-y text-sm">
                    {items.map((alert) => (
                      <li key={alert.id} className="flex flex-wrap items-center gap-2 py-2">
                        <SeverityBadge severity={alert.severity} />
                        <Link to={alertUrl(alert)} className="hover:underline">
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
      </div>
    </>
  )
}

/** Tanpa ini, gangguan bisa terjadi tanpa ada pesan yang sampai ke grup. */
function NotificationTrouble({ data }: { data: Summary['notifications'] }) {
  const parts = [
    data.gateways_down > 0 && `${number(data.gateways_down)} gateway tidak siap`,
    data.failed > 0 && `${number(data.failed)} pesan menunggu dikirim ulang`,
    data.dead > 0 && `${number(data.dead)} pesan tidak terkirim`,
  ].filter(Boolean)
  if (parts.length === 0) return null
  return (
    <p role="alert" className={`flex items-center gap-2 rounded-xl border p-3 text-sm ${BAD}`}>
      <MessageCircleWarning className="size-4 shrink-0" aria-hidden />
      Notifikasi WhatsApp/Telegram bermasalah: {parts.join(', ')}.
    </p>
  )
}

/** Tanpa worker, tidak ada polling: semua status di halaman berhenti berubah. */
export function WorkerTrouble({ system }: { system: Summary['system'] }) {
  const worker = system.find((part) => part.component === 'worker')
  if (!worker || worker.status === 'ok') return null
  return (
    <p role="alert" className={`flex items-center gap-2 rounded-xl border p-3 text-sm ${BAD}`}>
      <ServerCrash className="size-4 shrink-0" aria-hidden />
      Pemantau (worker) tidak berjalan, jadi status di halaman ini bisa sudah usang.
    </p>
  )
}

function FirstDevice() {
  const { admin } = usePermissions()
  const [adding, setAdding] = useState(false)
  return (
    <Card>
      <EmptyState icon={Network} title="Belum ada perangkat yang dipantau">
        {admin ? (
          <>
            <p>
              Siapkan alamat IP switch dan community SNMP-nya. Status dan trafik tampil setelah
              perangkat ditambahkan.
            </p>
            <Button className="mt-4" onClick={() => setAdding(true)}>
              <Plus aria-hidden /> Tambah perangkat pertama
            </Button>
          </>
        ) : (
          'Minta admin menambahkan perangkat pertama.'
        )}
      </EmptyState>
      {adding && <DeviceDialog onClose={() => setAdding(false)} />}
    </Card>
  )
}

function ServiceStatus({ counts }: { counts: StatusCounts }) {
  return <StatusCard title="Status layanan" counts={counts} idle="Dijeda" />
}

/** Warna status tetap sama di kedua tema; angka dan label selalu tampil di sampingnya. */
function StatusCard({ title, counts, idle }: { title: string; counts: StatusCounts; idle: string }) {
  const parts = [
    { label: 'Up', count: counts.up, color: 'bg-[#0ca30c]' },
    { label: 'Down', count: counts.down, color: 'bg-[#d03b3b]' },
    { label: 'Belum diketahui', count: counts.unknown, color: 'bg-slate-500' },
    { label: idle, count: counts.disabled, color: 'bg-slate-300 dark:bg-slate-700' },
  ]
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="flex h-3 gap-0.5 overflow-hidden rounded" aria-hidden>
          {parts
            .filter((part) => part.count > 0)
            .map((part) => (
              <div key={part.label} className={part.color} style={{ flexGrow: part.count }} />
            ))}
        </div>
        <dl className="space-y-2 text-sm">
          {parts.map((part) => (
            <div key={part.label} className="flex items-center gap-2">
              <span className={`size-2.5 rounded-full ${part.color}`} aria-hidden />
              <dt className="text-muted-foreground">{part.label}</dt>
              <dd className="ml-auto font-medium tabular-nums">{number(part.count)}</dd>
            </div>
          ))}
        </dl>
      </CardContent>
    </Card>
  )
}

const TONE = {
  neutral: 'bg-blue-100 text-blue-800 dark:bg-blue-400/15 dark:text-blue-300',
  good: 'bg-green-100 text-green-800 dark:bg-green-400/15 dark:text-green-300',
  bad: 'bg-red-100 text-red-800 dark:bg-red-400/15 dark:text-red-300',
}

export function Kpis({ data }: { data: Summary }) {
  const { devices, links, optical_warnings: optics, active_alerts: alerts, traffic } = data
  const other = [
    devices.unknown > 0 && `${devices.unknown} belum diketahui`,
    devices.disabled > 0 && `${devices.disabled} nonaktif`,
  ].filter(Boolean)
  return (
    <dl className="grid grid-cols-2 gap-3 lg:grid-cols-3">
      <Kpi
        icon={Cable}
        tone={links.down + links.degraded > 0 ? 'bad' : links.up > 0 ? 'good' : 'neutral'}
        label="Jalur up"
        value={`${links.up} / ${links.total}`}
        note={`${links.down} down, ${links.degraded} satu sisi down`}
      />
      <Kpi
        icon={Zap}
        tone={optics.critical > 0 ? 'bad' : 'neutral'}
        label="Peringatan redaman"
        value={number(optics.critical + optics.warning)}
        note={`${optics.critical} kritis, ${optics.warning} peringatan`}
      />
      <Kpi
        icon={Server}
        tone={devices.up > 0 ? 'good' : 'neutral'}
        label="Perangkat up"
        value={`${devices.up} / ${devices.total}`}
        note={other.join(', ')}
      />
      <Kpi
        icon={ServerCrash}
        tone={devices.down > 0 ? 'bad' : 'neutral'}
        label="Perangkat down"
        value={number(devices.down)}
      />
      <Kpi
        icon={BellRing}
        tone={alerts.critical > 0 ? 'bad' : 'neutral'}
        label="Alert aktif"
        value={number(alerts.critical + alerts.warning + alerts.info)}
        note={`${alerts.critical} kritis, ${alerts.warning} peringatan`}
      />
      <Kpi
        icon={Activity}
        tone="neutral"
        label="Trafik masuk"
        value={bps(traffic.rx_bps)}
        note={`Keluar ${bps(traffic.tx_bps)}`}
      />
    </dl>
  )
}

function Kpi({
  icon: Icon,
  tone,
  label,
  value,
  note,
}: {
  icon: LucideIcon
  tone: keyof typeof TONE
  label: string
  value: string
  note?: string
}) {
  return (
    <div className="rounded-xl bg-card p-4 ring-1 ring-foreground/10">
      <dt className="flex items-center justify-between gap-2 text-sm text-muted-foreground">
        {label}
        <span className={`rounded-lg p-2 ${TONE[tone]}`}>
          <Icon className="size-4" aria-hidden />
        </span>
      </dt>
      <dd className={`mt-1 text-2xl font-semibold ${tone === 'bad' ? 'text-red-700 dark:text-red-300' : ''}`}>
        {value}
      </dd>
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
