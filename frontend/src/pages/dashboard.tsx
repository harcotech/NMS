import { useQuery } from '@tanstack/react-query'
import {
  Activity,
  BellRing,
  Cable,
  CircleCheck,
  Globe,
  type LucideIcon,
  MessageCircleWarning,
  Network,
  Plus,
  ServerCrash,
  Server,
  Zap,
} from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Link } from 'react-router'

import { LinkBoard, PopStatus, SystemStatus, Ticker } from '@/components/noc'
import { DeviceDialog } from '@/components/device-dialog'
import { HealthPanel } from '@/components/health-panel'
import { LinkTimeline } from '@/components/link-timeline'
import { OpticsGauges } from '@/components/optics-gauges'
import { ServiceLatency, ServiceStatus } from '@/components/service-panels'
import { EmptyState, QueryView } from '@/components/states'
import { BAD, SeverityBadge } from '@/components/status'
import { TimeBar } from '@/components/time-bar'
import { TotalTraffic, TrafficSpark } from '@/components/total-traffic'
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
import { useTimeRange } from '@/lib/time-range'

/** Tampilan panel padat; berlaku untuk semua kartu di dashboard. */
const PANELS =
  'space-y-3 **:data-[slot=card]:rounded-lg **:data-[slot=card]:[--card-spacing:--spacing(3)] **:data-[slot=card-title]:text-sm'
/** Panel berdampingan di layar lebar. Panel yang tidak tampil memberi tempatnya ke sebelahnya. */
const ROW = 'flex flex-col gap-3 *:min-w-0 xl:flex-row xl:*:flex-1'

export function DashboardPage() {
  const summary = useSummary()
  const time = useTimeRange('nms-dashboard-range', '24 jam')
  const { data } = summary
  return (
    <div data-wide className={PANELS}>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 bg-background md:sticky md:top-0 md:z-20 md:-mx-8 md:-mt-8 md:border-b md:px-8 md:py-3">
        <h1 className="text-2xl font-semibold tracking-tight">Dashboard</h1>
        <TimeBar time={time} />
      </div>
      <QueryView query={summary}>
        {(data) => (
          <>
            <WorkerTrouble system={data.system} />
            <NotificationTrouble data={data.notifications} />
            <Kpis data={data} spark={data.devices.total > 0 && <TrafficSpark range={time.range} />} />
          </>
        )}
      </QueryView>
      {data?.devices.total === 0 && (
        <>
          {data.services.total > 0 && (
            <>
              <ServiceStatus range={time.range} />
              <ServiceLatency time={time} />
            </>
          )}
          <FirstDevice />
          <div className={ROW}>
            <ActiveAlerts />
            <Ticker />
          </div>
        </>
      )}
      {/* Panel ini mengambil datanya sendiri, jadi tetap tampil walau ringkasannya gagal dimuat. */}
      {!summary.isPending && data?.devices.total !== 0 && (
        <>
          <div className="grid grid-cols-1 gap-3 *:min-w-0 xl:grid-cols-3">
            <div className="*:h-full xl:col-span-2">
              <ServiceStatus range={time.range} />
            </div>
            <ActiveAlerts />
          </div>
          <div className={ROW}>
            <ServiceLatency time={time} />
            <TotalTraffic time={time} />
          </div>
          <div className={ROW}>
            <LinkBoard />
            <LinkTimeline range={time.range} />
          </div>
          <div className={ROW}>
            <OpticsGauges />
            <HealthPanel />
          </div>
          {data && (
            <div className={ROW}>
              <DeviceStatus counts={data.devices} />
              <PopStatus pops={data.pops} />
              <SystemStatus data={data} />
            </div>
          )}
          <div className={ROW}>
            {data && <TopInterfaces rows={data.top_interfaces} />}
            <Ticker />
          </div>
        </>
      )}
    </div>
  )
}

function ActiveAlerts() {
  const alerts = useQuery({
    queryKey: ['alerts', 'recent'],
    queryFn: async () => {
      const params = { status: 'active', limit: 8 }
      return (await api.get<Page<Alert>>('/alerts', { params })).data
    },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Alert aktif terbaru</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={alerts}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState icon={CircleCheck} title="Tidak ada alert aktif" />
            ) : (
              <>
                <ul className="divide-y text-sm">
                  {items.map((alert) => (
                    <li key={alert.id} className="flex flex-wrap items-center gap-2 py-2">
                      <SeverityBadge severity={alert.severity} />
                      <Link to={alertUrl(alert)} className="min-w-0 wrap-anywhere hover:underline">
                        {alert.message}
                      </Link>
                      <span className="ml-auto text-muted-foreground">{ago(alert.triggered_at)}</span>
                    </li>
                  ))}
                </ul>
                {total > items.length && (
                  <Link to="/alerts" className="mt-2 inline-block text-xs text-muted-foreground hover:underline">
                    Lihat semua {number(total)} alert
                  </Link>
                )}
              </>
            )
          }
        </QueryView>
      </CardContent>
    </Card>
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

/** Warna status tetap sama di kedua tema; angka dan label selalu tampil di sampingnya. */
const COLOR = {
  up: 'bg-[#0ca30c]',
  degraded: 'bg-[#d99a00]',
  down: 'bg-[#d03b3b]',
  info: 'bg-chart-1',
  unknown: 'bg-slate-500',
  disabled: 'bg-slate-300 dark:bg-slate-700',
}

type Shares = Partial<Record<keyof typeof COLOR, number>>

/** Perbandingan jumlah dalam satu garis. Tanpa isi, yang tampil hanya dasarnya. */
function ShareBar({ shares, className }: { shares: Shares; className: string }) {
  return (
    <div className={`flex gap-0.5 overflow-hidden bg-muted ${className}`} aria-hidden>
      {(Object.keys(COLOR) as (keyof typeof COLOR)[]).map((look) => {
        const count = shares[look] ?? 0
        return count > 0 && <div key={look} className={COLOR[look]} style={{ flexGrow: count }} />
      })}
    </div>
  )
}

function DeviceStatus({ counts }: { counts: StatusCounts }) {
  const parts = [
    { label: 'Up', look: 'up' },
    { label: 'Down', look: 'down' },
    { label: 'Belum diketahui', look: 'unknown' },
    { label: 'Nonaktif', look: 'disabled' },
  ] as const
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Status perangkat</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <ShareBar shares={counts} className="h-3 rounded" />
        <dl className="space-y-2 text-sm">
          {parts.map(({ label, look }) => (
            <div key={look} className="flex items-center gap-2">
              <span className={`size-2.5 rounded-full ${COLOR[look]}`} aria-hidden />
              <dt className="text-muted-foreground">{label}</dt>
              <dd className="ml-auto font-medium tabular-nums">{number(counts[look])}</dd>
            </div>
          ))}
        </dl>
      </CardContent>
    </Card>
  )
}

/** `value` mewarnai angkanya, `icon` ikonnya, dan `card` memberi rona tipis di kartunya. */
const TONE = {
  neutral: { value: '', icon: 'bg-accent text-primary dark:text-blue-300', card: '' },
  good: {
    value: 'text-green-700 dark:text-green-400',
    icon: 'bg-green-600/10 text-green-700 dark:bg-green-400/10 dark:text-green-400',
    card: 'bg-linear-to-br from-green-500/10 to-transparent to-60%',
  },
  warn: {
    value: 'text-amber-700 dark:text-amber-400',
    icon: 'bg-amber-600/10 text-amber-700 dark:bg-amber-400/10 dark:text-amber-400',
    card: 'bg-linear-to-br from-amber-500/15 to-transparent to-60%',
  },
  bad: {
    value: 'text-red-700 dark:text-red-400',
    icon: 'bg-red-600/10 text-red-700 dark:bg-red-400/10 dark:text-red-400',
    card: 'bg-linear-to-br from-red-500/20 to-transparent to-60%',
  },
}

type Tone = keyof typeof TONE

function listed(...parts: (string | false)[]): string {
  return parts.filter(Boolean).join(', ')
}

/** `spark`: grafik kecil di bawah angka trafik. */
export function Kpis({ data, spark }: { data: Summary; spark?: ReactNode }) {
  const { devices, services, links, optical_warnings: optics, active_alerts: alerts, traffic } = data
  const tone = ({ up, down }: { up: number; down: number }): Tone => (down > 0 ? 'bad' : up > 0 ? 'good' : 'neutral')
  const worst = ({ critical, warning }: { critical: number; warning: number }, calm: Tone): Tone =>
    critical > 0 ? 'bad' : warning > 0 ? 'warn' : calm
  return (
    <dl className="grid grid-cols-2 gap-3 sm:grid-cols-3 xl:grid-cols-6">
      <Kpi
        icon={Cable}
        tone={links.down === 0 && links.degraded > 0 ? 'warn' : tone(links)}
        label="Jalur up"
        value={links.up}
        total={links.total}
        note={
          links.total === 0
            ? 'Belum ada jalur'
            : listed(
                `${links.down} down`,
                links.degraded > 0 && `${links.degraded} satu sisi down`,
                links.unknown > 0 && `${links.unknown} belum diketahui`,
                links.disabled > 0 && `${links.disabled} nonaktif`,
              )
        }
        shares={links}
      />
      <Kpi
        icon={Globe}
        tone={tone(services)}
        label="Layanan up"
        value={services.up}
        total={services.total}
        note={
          services.total === 0
            ? 'Belum ada layanan'
            : listed(
                `${services.down} down`,
                services.unknown > 0 && `${services.unknown} belum diketahui`,
                services.disabled > 0 && `${services.disabled} dijeda`,
              )
        }
        shares={services}
      />
      <Kpi
        icon={Server}
        tone={tone(devices)}
        label="Perangkat up"
        value={devices.up}
        total={devices.total}
        note={
          devices.total === 0
            ? 'Belum ada perangkat'
            : listed(
                `${devices.down} down`,
                devices.unknown > 0 && `${devices.unknown} belum diketahui`,
                devices.disabled > 0 && `${devices.disabled} nonaktif`,
              )
        }
        shares={devices}
      />
      <Kpi
        icon={Zap}
        // Nol juga terjadi bila belum ada redaman yang terbaca, jadi tidak diberi warna hijau.
        tone={worst(optics, 'neutral')}
        label="Peringatan redaman"
        value={number(optics.critical + optics.warning)}
        note={`${optics.critical} kritis, ${optics.warning} peringatan`}
        shares={{ degraded: optics.warning, down: optics.critical }}
      />
      <Kpi
        icon={BellRing}
        tone={worst(alerts, alerts.info > 0 ? 'neutral' : 'good')}
        label="Alert aktif"
        value={number(alerts.critical + alerts.warning + alerts.info)}
        note={`${alerts.critical} kritis, ${alerts.warning} peringatan`}
        shares={{ info: alerts.info, degraded: alerts.warning, down: alerts.critical }}
      />
      <Kpi
        icon={Activity}
        tone="neutral"
        label="Trafik masuk"
        value={bps(traffic.rx_bps)}
        note={`Keluar ${bps(traffic.tx_bps)}`}
      >
        {spark}
      </Kpi>
    </dl>
  )
}

function Kpi({
  icon: Icon,
  tone,
  label,
  value,
  total,
  note,
  shares,
  children,
}: {
  icon: LucideIcon
  tone: Tone
  label: string
  value: string | number
  total?: number
  note: string
  shares?: Shares
  children?: ReactNode
}) {
  const look = TONE[tone]
  return (
    <div className="overflow-hidden rounded-lg bg-card ring-1 ring-foreground/10">
      <div className={`flex h-full flex-col ${look.card}`}>
        <div className="p-3">
          <dt className="flex items-center gap-2 text-xs font-medium text-muted-foreground">
            <span className={`rounded-md p-1.5 ${look.icon}`}>
              <Icon className="size-4 shrink-0" aria-hidden />
            </span>
            {label}
          </dt>
          <dd className={`mt-2 text-3xl leading-none font-semibold whitespace-nowrap tabular-nums ${look.value}`}>
            {value}
            {total !== undefined && <span className="text-lg font-medium text-muted-foreground"> / {total}</span>}
          </dd>
          <dd className="mt-2 text-xs text-muted-foreground">{note}</dd>
        </div>
        {children && <dd className="mt-auto">{children}</dd>}
        {shares && (
          <dd className="mt-auto px-3 pb-3">
            <ShareBar shares={shares} className="h-1.5 rounded-full" />
          </dd>
        )}
      </div>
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
