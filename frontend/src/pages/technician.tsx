import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Cable, ChevronDown, CircleCheck, LogOut, Network, Wifi, WifiOff, Zap } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Brand, ThemeToggle } from '@/components/brand'
import { HealthFigures } from '@/components/health-figures'
import { PonPanel } from '@/components/pon-panel'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { DeviceBadge, LinkBadge, MaintenanceBadge, OpticalBadge, OtdrBadge, PathBadge, SeverityBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import {
  type Alert,
  api,
  type BoardDevice,
  fetchAll,
  type Interface,
  type LinkSide,
  type NetworkLink,
  type OpticsPort,
} from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { ago, bps, dbm, duration, number, stamp } from '@/lib/format'
import { EDGE, worstFirst } from '@/lib/links'
import { LIVE, useLive, useLiveUpdates } from '@/lib/live'
import { useNow } from '@/lib/now'
import { useSummary } from '@/lib/summary'
import { Kpis, WorkerTrouble } from '@/pages/dashboard'

/**
 * Satu-satunya halaman untuk role `technician`: hanya melihat, tanpa menu dan tanpa tautan ke halaman lain.
 * Endpoint yang dipakai di sini harus ada di `technician_may` di server.
 */
export function TechnicianPage() {
  useLiveUpdates(useQueryClient())
  const summary = useSummary()
  const optics = useQuery({
    queryKey: ['optics', 'all'],
    // Polling tidak mengirim event untuk redaman, dan nilainya hanya berubah tiap 5 menit.
    refetchInterval: 60_000,
    queryFn: () => fetchAll<OpticsPort>('/optics'),
  })
  return (
    <div className="min-h-svh bg-background">
      <Header />
      <main className="mx-auto max-w-6xl space-y-5 p-4 md:p-8">
        <h1 className="text-2xl font-semibold tracking-tight">Dashboard teknisi</h1>
        <QueryView query={summary}>
          {(data) => (
            <>
              <WorkerTrouble system={data.system} />
              <Kpis data={data} />
            </>
          )}
        </QueryView>
        <Troubles />
        <Links optics={optics.data} />
        <PonPanel />
        <Devices />
        <Section title="Redaman SFP">
          <QueryView query={optics}>{(ports) => <Optics ports={ports} />}</QueryView>
        </Section>
      </main>
    </div>
  )
}

function Header() {
  const live = useLive((s) => s.status)
  const user = useAuth((s) => s.user)
  const signOut = useAuth((s) => s.signOut)
  const logout = useMutation({ mutationFn: () => api.post('/auth/logout'), onSuccess: signOut })
  const Signal = live === 'open' ? Wifi : WifiOff
  return (
    <header className="dark sticky top-0 z-10 border-b bg-background text-foreground">
      <div className="mx-auto flex max-w-6xl items-center gap-2 px-4 py-3 md:px-8">
        <Brand />
        <span role="status" className="ml-auto flex items-center gap-1.5 text-xs text-muted-foreground">
          <Signal className={`size-3.5 ${live === 'open' ? 'text-green-400' : ''}`} aria-hidden />
          {LIVE[live]}
        </span>
        <span className="hidden max-w-40 truncate text-sm sm:inline">{user?.username}</span>
        <ThemeToggle />
        <Button
          variant="ghost"
          size="icon"
          aria-label="Keluar"
          title="Keluar"
          disabled={logout.isPending}
          onClick={() => logout.mutate()}
        >
          <LogOut aria-hidden />
        </Button>
      </div>
      <InlineError error={logout.error} />
    </header>
  )
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>{children}</CardContent>
    </Card>
  )
}

const SHOWN = 50

function Troubles() {
  const now = useNow()
  const query = useQuery({
    queryKey: ['alerts', 'technician'],
    queryFn: async () => {
      const params = { status: 'active', limit: SHOWN }
      return (await api.get<{ items: Alert[]; total: number }>('/alerts', { params })).data
    },
  })
  return (
    <Section title="Gangguan aktif">
      <QueryView query={query}>
        {({ items, total }) =>
          items.length === 0 ? (
            <EmptyState icon={CircleCheck} title="Tidak ada gangguan" />
          ) : (
            <>
              <ul className="divide-y text-sm">
                {items.map((alert) => (
                  <li key={alert.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2">
                    <SeverityBadge severity={alert.severity} />
                    <span className="min-w-0 font-medium break-words">{alert.message}</span>
                    <span className="text-muted-foreground tabular-nums sm:ml-auto">
                      {stamp(alert.triggered_at)}, {duration(now - Date.parse(alert.triggered_at))}
                    </span>
                  </li>
                ))}
              </ul>
              {total > items.length && (
                <p className="mt-2 text-sm text-muted-foreground">
                  {items.length} terbaru dari {total} gangguan.
                </p>
              )}
            </>
          )
        }
      </QueryView>
    </Section>
  )
}

function Links({ optics }: { optics: OpticsPort[] | undefined }) {
  const now = useNow()
  const query = useQuery({ queryKey: ['links', 'all'], queryFn: () => fetchAll<NetworkLink>('/links') })
  return (
    <Section title="Jalur antar-POP">
      <QueryView query={query}>
        {(links) => {
          const active = links.filter((link) => link.enabled)
          if (active.length === 0) return <EmptyState icon={Cable} title="Belum ada jalur" />
          return (
            <ul className="grid gap-3 md:grid-cols-2">
              {worstFirst(active).map((link) => {
                const at = link.down_since ?? link.last_state_change_at
                return (
                  <li key={link.id} className={`space-y-3 rounded-lg border border-l-4 p-3 text-sm ${EDGE[link.status]}`}>
                    <div className="flex items-start justify-between gap-2">
                      <p className="min-w-0 font-medium break-words">{link.name}</p>
                      <PathBadge status={link.status} />
                    </div>
                    {at && (
                      <p className="text-xs text-muted-foreground tabular-nums">
                        {stamp(at)}, {duration(now - Date.parse(at))}
                      </p>
                    )}
                    {link.maintenance_until && <MaintenanceBadge until={link.maintenance_until} />}
                    <div className="grid grid-cols-2 gap-3">
                      <Side side={link.a} optics={optics} />
                      <Side side={link.b} optics={optics} />
                    </div>
                  </li>
                )
              })}
            </ul>
          )
        }}
      </QueryView>
    </Section>
  )
}

function Side({ side, optics }: { side: LinkSide; optics: OpticsPort[] | undefined }) {
  const sfp = optics?.find((port) => port.interface_id === side.interface_id)?.snapshot
  return (
    <div className="min-w-0 space-y-1">
      <p className="font-medium break-words">{side.pop_name ?? side.device_name}</p>
      <p className="text-xs break-words text-muted-foreground">
        {side.device_name} {side.if_name ?? `#${side.if_index}`}
      </p>
      <div className="flex flex-wrap gap-1">
        {/* Status port baru terbaca pada polling berikutnya. */}
        <LinkBadge admin={side.otdr_until ? 2 : null} oper={side.oper_status} />
        {side.otdr_until && <OtdrBadge until={side.otdr_until} />}
      </div>
      {sfp && (
        <p className="flex flex-wrap items-center gap-1 text-xs tabular-nums">
          RX {dbm(sfp.rx_power_dbm)} <OpticalBadge status={sfp.status} rx={sfp.rx_power_dbm} />
        </p>
      )}
    </div>
  )
}

function Devices() {
  const [open, setOpen] = useState<string>()
  const query = useQuery({
    queryKey: ['devices', 'board'],
    refetchInterval: 30_000,
    queryFn: async () => (await api.get<BoardDevice[]>('/dashboard/devices')).data,
  })
  return (
    <Section title="Perangkat dan status port">
      <QueryView query={query}>
        {(devices) =>
          devices.length === 0 ? (
            <EmptyState icon={Network} title="Belum ada perangkat" />
          ) : (
            <ul className="divide-y text-sm">
              {devices.map((device) => {
                const shown = open === device.id
                return (
                  <li key={device.id}>
                    <button
                      type="button"
                      aria-expanded={shown}
                      className="flex w-full flex-wrap items-center gap-x-3 gap-y-1 py-3 text-left"
                      onClick={() => setOpen(shown ? undefined : device.id)}
                    >
                      <span className="min-w-0">
                        <span className="block font-medium break-words">{device.name}</span>
                        <span className="text-xs text-muted-foreground">
                          {device.pop_name ?? 'Tanpa POP'}, terlihat {ago(device.last_seen_at)}
                        </span>
                        <HealthFigures health={device.health} />
                      </span>
                      <span className="ml-auto flex flex-wrap items-center gap-2">
                        {device.maintenance_until && <MaintenanceBadge until={device.maintenance_until} />}
                        <DeviceBadge device={{ status: device.status, enabled: true }} />
                        <ChevronDown className={`size-4 transition-transform ${shown ? 'rotate-180' : ''}`} aria-hidden />
                      </span>
                    </button>
                    {shown && <Ports device={device.id} />}
                  </li>
                )
              })}
            </ul>
          )
        }
      </QueryView>
    </Section>
  )
}

function Ports({ device }: { device: string }) {
  const query = useQuery({
    queryKey: ['device', device, 'board-ports'],
    queryFn: () => fetchAll<Interface>(`/devices/${device}/interfaces`),
  })
  return (
    <QueryView query={query}>
      {(ports) =>
        ports.length === 0 ? (
          <EmptyState title="Belum ada data port" />
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Port</TableHead>
                <TableHead>Status</TableHead>
                <TableHead>Redaman RX</TableHead>
                <TableHead className="text-right">Trafik masuk</TableHead>
                <TableHead className="text-right">Trafik keluar</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody className="tabular-nums">
              {ports.map((port) => {
                // Sampel terakhir interface yang sudah hilang bukan trafik sekarang.
                const gone = port.oper_status === 6
                return (
                  <TableRow key={port.id}>
                    <TableCell>
                      <span className="font-medium">{port.if_name ?? port.if_descr ?? `#${port.if_index}`}</span>
                      <span className="block text-xs text-muted-foreground">{port.if_alias}</span>
                    </TableCell>
                    <TableCell>
                      <LinkBadge admin={port.admin_status} oper={port.oper_status} />
                      {port.oper_status !== 1 && port.last_state_change_at && (
                        <span className="mt-1 block text-xs text-muted-foreground">
                          sejak {stamp(port.last_state_change_at)}
                        </span>
                      )}
                    </TableCell>
                    <TableCell>
                      {port.optics.optical_status ? (
                        <span className="flex flex-col items-start gap-1 sm:flex-row sm:items-center sm:gap-2">
                          {dbm(port.optics.rx_power_dbm)}
                          <OpticalBadge status={port.optics.optical_status} rx={port.optics.rx_power_dbm} />
                        </span>
                      ) : (
                        '-'
                      )}
                    </TableCell>
                    <TableCell className="text-right">{bps(gone ? null : port.latest.rx_bps)}</TableCell>
                    <TableCell className="text-right">{bps(gone ? null : port.latest.tx_bps)}</TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        )
      }
    </QueryView>
  )
}

/** Urutannya dari server: kritis, peringatan, aman, lalu belum dinilai. */
function Optics({ ports }: { ports: OpticsPort[] }) {
  if (ports.length === 0) {
    return (
      <EmptyState icon={Zap} title="Belum ada data SFP">
        Terisi otomatis dari switch yang melaporkan redaman.
      </EmptyState>
    )
  }
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>Port</TableHead>
          <TableHead>Redaman RX</TableHead>
          <TableHead>Status port</TableHead>
          <TableHead className="text-right">Daya TX</TableHead>
          <TableHead className="text-right">Suhu</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody className="tabular-nums">
        {ports.map((port) => (
          <TableRow key={port.interface_id}>
            <TableCell>
              <span className="font-medium">
                {port.device_name} {port.if_name ?? `#${port.if_index}`}
              </span>
              <span className="block text-xs text-muted-foreground">{port.if_alias ?? port.pop_name}</span>
            </TableCell>
            <TableCell>
              <span className="flex flex-col items-start gap-1 sm:flex-row sm:items-center sm:gap-2">
                {dbm(port.snapshot.rx_power_dbm)}
                <OpticalBadge status={port.snapshot.status} rx={port.snapshot.rx_power_dbm} />
              </span>
            </TableCell>
            <TableCell>
              <LinkBadge admin={null} oper={port.oper_status} />
            </TableCell>
            <TableCell className="text-right">{dbm(port.snapshot.tx_power_dbm)}</TableCell>
            <TableCell className="text-right">
              {port.snapshot.temperature_c == null ? '-' : `${number(port.snapshot.temperature_c, 1)} °C`}
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}
