import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, CircleCheck, Pencil, PlugZap, PowerOff, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { Confirm } from '@/components/confirm'
import { DeviceDialog } from '@/components/device-dialog'
import { Pagination } from '@/components/fields'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { BAD, DeviceBadge, GOOD, LinkBadge, MaintenanceBadge, OpticalBadge } from '@/components/status'
import { HealthCards } from '@/components/health-card'
import { MaintenanceButton } from '@/components/maintenance'
import { OpticsCard } from '@/components/optics-card'
import { PonPanel } from '@/components/pon-panel'
import { PortControlDialog, PortSwitch } from '@/components/port-control'
import { TimeBar } from '@/components/time-bar'
import { TrafficChart } from '@/components/traffic-chart'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Switch } from '@/components/ui/switch'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type Device, type InterfaceList, type SnmpTestResult } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, bps, dbm, number, stamp, uptime } from '@/lib/format'
import { celsius } from '@/lib/health'
import { type TimeControl, useTimeRange } from '@/lib/time-range'

const LIMIT = 50
const COUNTER = 'Total counter di perangkat, RX dan TX, sejak terakhir direset. Bukan kejadian baru.'

export function DevicePage() {
  const { id = '' } = useParams()
  const query = useQuery({
    queryKey: ['device', id],
    queryFn: async () => (await api.get<Device>(`/devices/${id}`)).data,
  })
  return (
    <>
      <Link
        to="/devices"
        className="inline-flex items-center gap-1 text-sm text-muted-foreground hover:underline"
      >
        <ArrowLeft className="size-4" aria-hidden /> Semua perangkat
      </Link>
      <QueryView query={query}>
        {(device) => (
          <>
            <Header device={device} />
            <Details device={device} />
            <Measurements key={device.id} device={device} />
          </>
        )}
      </QueryView>
    </>
  )
}

function Header({ device }: { device: Device }) {
  const { admin, operate } = usePermissions()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [dialog, setDialog] = useState<'edit' | 'delete' | 'ports'>()
  const test = useMutation({
    mutationFn: async () =>
      (await api.post<SnmpTestResult>(`/devices/${device.id}/test-snmp`)).data,
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/devices/${device.id}`),
    onSuccess: async () => {
      await navigate('/devices')
      client.removeQueries({ queryKey: ['device', device.id] })
      await client.invalidateQueries()
    },
  })
  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">{device.name}</h1>
        <DeviceBadge device={device} />
        {device.maintenance_until && <MaintenanceBadge until={device.maintenance_until} />}
        <div className="flex flex-wrap gap-2 sm:ml-auto">
          {operate && (
            <>
              <Button variant="outline" disabled={test.isPending} onClick={() => test.mutate()}>
                <PlugZap aria-hidden /> {test.isPending ? 'Menguji...' : 'Uji SNMP'}
              </Button>
              <MaintenanceButton path={`/devices/${device.id}`} name={device.name} until={device.maintenance_until} />
              <Button variant="outline" onClick={() => setDialog('edit')}>
                <Pencil aria-hidden /> Ubah
              </Button>
            </>
          )}
          {admin && (
            <Button variant="outline" onClick={() => setDialog('ports')}>
              <PowerOff aria-hidden /> Kontrol port
            </Button>
          )}
          {admin && (
            <Button variant="destructive" onClick={() => setDialog('delete')}>
              <Trash2 aria-hidden /> Hapus
            </Button>
          )}
        </div>
      </div>
      <InlineError error={test.error} />
      {test.data && !test.isPending && <TestResult result={test.data} />}
      {dialog === 'edit' && <DeviceDialog device={device} onClose={() => setDialog(undefined)} />}
      {dialog === 'ports' && <PortControlDialog device={device} onClose={() => setDialog(undefined)} />}
      {dialog === 'delete' && (
        <Confirm
          title={`Hapus ${device.name}?`}
          action="Hapus perangkat"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onClose={() => setDialog(undefined)}
        >
          Seluruh riwayat metrik, alert, dan pantauan Netwatch perangkat ini ikut terhapus dan tidak bisa dikembalikan.
        </Confirm>
      )}
    </>
  )
}

function TestResult({ result }: { result: SnmpTestResult }) {
  if (!result.success) {
    return (
      <p role="alert" className={`rounded-lg border p-3 text-sm ${BAD}`}>
        Uji SNMP gagal: {result.error?.message}
      </p>
    )
  }
  return (
    <p
      role="status"
      className={`flex items-center gap-2 rounded-lg border p-3 text-sm ${GOOD}`}
    >
      <CircleCheck className="size-4 shrink-0" aria-hidden />
      Perangkat menjawab dalam {result.duration_ms} ms: {result.system?.name ?? result.system?.descr}
    </p>
  )
}

function Details({ device }: { device: Device }) {
  const { snmp } = device
  const rows: [string, string | null][] = [
    ['POP', device.pop_name],
    ['Alamat', `${device.hostname_or_ip}:${device.snmp_port}`],
    ['SNMP', [snmp.version, snmp.username, snmp.security_level].filter(Boolean).join(', ')],
    ['Interval', `${device.poll_interval_sec} detik`],
    ['Terakhir terlihat', ago(device.last_seen_at)],
    ['Uptime', uptime(device.sys_uptime_cs)],
    ['Nama sistem', device.sys_name],
    ['Lokasi', device.sys_location],
    ['Kontak', device.sys_contact],
    ['Vendor dan model', [device.vendor, device.model].filter(Boolean).join(' ')],
    ['Deskripsi', device.sys_descr],
  ]
  return (
    <Card>
      <CardContent>
        <dl className="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-4">
          {rows.map(([label, value]) => (
            <div key={label} className={label === 'Deskripsi' ? 'sm:col-span-2' : undefined}>
              <dt className="text-muted-foreground">{label}</dt>
              <dd className="break-words">{value || '-'}</dd>
            </div>
          ))}
        </dl>
      </CardContent>
    </Card>
  )
}

/** Semua grafik di halaman ini memakai rentang waktu yang sama. */
function Measurements({ device }: { device: Device }) {
  const time = useTimeRange()
  return (
    <>
      {device.last_seen_at && <TimeBar time={time} />}
      <HealthCards device={device} time={time} />
      <PonPanel deviceId={device.id} />
      <Interfaces device={device} time={time} />
    </>
  )
}

function Interfaces({ device, time }: { device: Device; time: TimeControl }) {
  const { operate } = usePermissions()
  const client = useQueryClient()
  const [offset, setOffset] = useState(0)
  const [selected, setSelected] = useState<string>()
  const [inactive, setInactive] = useState(false)
  const query = useQuery({
    queryKey: ['device', device.id, 'interfaces', offset, inactive],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = { limit: LIMIT, offset, include_inactive: inactive }
      return (await api.get<InterfaceList>(`/devices/${device.id}/interfaces`, { params })).data
    },
  })
  const monitor = useMutation({
    mutationFn: (change: { id: string; is_monitored: boolean }) =>
      api.patch(`/interfaces/${change.id}`, { is_monitored: change.is_monitored }),
    onSettled: () => client.invalidateQueries({ queryKey: ['device', device.id] }),
  })
  return (
    <QueryView query={query}>
      {({ items, total, hidden }) => {
        const current = items.find((i) => i.id === selected) ?? items.find((i) => i.oper_status === 1) ?? items[0]
        return (
          <>
            {current && (
              <TrafficChart iface={current} pollIntervalSec={device.poll_interval_sec} time={time} />
            )}
            {current && (current.is_sfp || current.optics.optical_status) && (
              <OpticsCard
                key={current.id}
                interfaceId={current.id}
                deviceId={device.id}
                title={current.if_name ?? current.if_descr ?? `#${current.if_index}`}
                pollIntervalSec={device.poll_interval_sec}
                time={time}
              />
            )}
            <Card>
              <CardHeader className="flex flex-wrap items-center justify-between gap-2">
                <CardTitle>
                  <h2>Interface ({total})</h2>
                </CardTitle>
                {(hidden > 0 || inactive) && (
                  <label
                    className="flex items-center gap-2 text-sm text-muted-foreground"
                    title="Interface yang sudah digantikan, misalnya VPN yang tersambung ulang"
                  >
                    <Switch
                      checked={inactive}
                      onCheckedChange={(on) => {
                        setInactive(on)
                        setOffset(0)
                      }}
                    />
                    Tampilkan interface tidak aktif{!inactive && ` (${hidden})`}
                  </label>
                )}
              </CardHeader>
              <CardContent>
                <InlineError error={monitor.error} />
                {items.length === 0 ? (
                  <EmptyState title="Belum ada interface">
                    Daftar ini terisi setelah polling pertama berhasil.
                  </EmptyState>
                ) : (
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Interface</TableHead>
                        <TableHead>Status</TableHead>
                        <TableHead className="text-right">Kecepatan</TableHead>
                        <TableHead className="text-right">RX</TableHead>
                        <TableHead className="text-right">TX</TableHead>
                        <TableHead>Redaman RX</TableHead>
                        <TableHead className="text-right">Suhu SFP</TableHead>
                        <TableHead className="text-right" title={COUNTER}>
                          Error
                          <span className="block text-xs font-normal text-muted-foreground">total</span>
                        </TableHead>
                        <TableHead className="text-right" title={COUNTER}>
                          Discard
                          <span className="block text-xs font-normal text-muted-foreground">total</span>
                        </TableHead>
                        <TableHead>Pantau</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody className="tabular-nums">
                      {items.map((iface) => {
                        const name = iface.if_name ?? iface.if_descr ?? `#${iface.if_index}`
                        const { latest } = iface
                        // Tidak ada lagi di perangkat: sampel terakhirnya bukan trafik sekarang.
                        const gone = iface.oper_status === 6
                        return (
                          <TableRow
                            key={iface.id}
                            data-state={iface.id === current?.id ? 'selected' : undefined}
                          >
                            <TableCell>
                              <button
                                type="button"
                                className="font-medium hover:underline"
                                title="Tampilkan grafik"
                                aria-pressed={iface.id === current?.id}
                                onClick={() => setSelected(iface.id)}
                              >
                                {name}
                              </button>
                              <span className="block text-xs text-muted-foreground">
                                {iface.if_alias ?? iface.mac_address}
                              </span>
                            </TableCell>
                            <TableCell>
                              <LinkBadge admin={iface.admin_status} oper={iface.oper_status} offUntil={iface.off_until} />
                              {iface.last_state_change_at && (
                                <span className="block text-xs text-muted-foreground">
                                  sejak {stamp(iface.last_state_change_at)}
                                </span>
                              )}
                              {operate && (iface.controllable || iface.off_until) && (
                                <div className="mt-2">
                                  <PortSwitch
                                    port={{ interface_id: iface.id, name, device: device.name }}
                                    offUntil={iface.off_until}
                                  />
                                </div>
                              )}
                            </TableCell>
                            <TableCell className="text-right">{bps(iface.speed_bps)}</TableCell>
                            <TableCell className="text-right">{bps(gone ? null : latest.rx_bps)}</TableCell>
                            <TableCell className="text-right">{bps(gone ? null : latest.tx_bps)}</TableCell>
                            <TableCell>
                              {iface.optics.optical_status ? (
                                <span className="flex items-center gap-2">
                                  {dbm(iface.optics.rx_power_dbm)}
                                  <OpticalBadge status={iface.optics.optical_status} rx={iface.optics.rx_power_dbm} />
                                </span>
                              ) : (
                                '-'
                              )}
                            </TableCell>
                            <TableCell className="text-right">{celsius(iface.optics.temperature_c)}</TableCell>
                            <TableCell className="text-right">
                              {sum(latest.rx_errors, latest.tx_errors)}
                            </TableCell>
                            <TableCell className="text-right">
                              {sum(latest.rx_discards, latest.tx_discards)}
                            </TableCell>
                            <TableCell>
                              <Switch
                                aria-label={`Pantau ${name}`}
                                checked={iface.is_monitored}
                                disabled={!operate || monitor.isPending}
                                onCheckedChange={(is_monitored) =>
                                  monitor.mutate({ id: iface.id, is_monitored })
                                }
                              />
                            </TableCell>
                          </TableRow>
                        )
                      })}
                    </TableBody>
                  </Table>
                )}
                <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
              </CardContent>
            </Card>
          </>
        )
      }}
    </QueryView>
  )
}

function sum(a: number | null, b: number | null): string {
  return a == null && b == null ? '-' : number((a ?? 0) + (b ?? 0))
}
