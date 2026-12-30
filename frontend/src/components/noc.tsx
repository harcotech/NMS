import { useQuery } from '@tanstack/react-query'
import { Cable, CircleCheck, CircleX, Radio, TriangleAlert } from 'lucide-react'
import { Link } from 'react-router'

import { EmptyState, QueryView } from '@/components/states'
import { MaintenanceBadge, PathBadge, PopBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type Device, fetchAll, type NetworkLink, type Summary } from '@/lib/api'
import { ago, bytes, duration, stamp } from '@/lib/format'
import { EDGE, worstFirst } from '@/lib/links'
import { useTicker } from '@/lib/live'
import { useNow } from '@/lib/now'

const MAX_CARDS = 12

function useAllLinks() {
  return useQuery({ queryKey: ['links', 'all'], queryFn: () => fetchAll<NetworkLink>('/links') })
}

/** Satu kartu per jalur, yang bermasalah lebih dulu. */
export function LinkBoard() {
  const query = useAllLinks()
  const now = useNow()
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Jalur antar-POP</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="@container">
        <QueryView query={query}>
          {(links) =>
            links.length === 0 ? (
              <EmptyState icon={Cable} title="Belum ada jalur">
                Pasangkan port antar-switch di halaman{' '}
                <Link to="/links" className="underline">
                  Jalur
                </Link>
                .
              </EmptyState>
            ) : (
              <>
                <ul className="grid gap-3 @md:grid-cols-2 @4xl:grid-cols-3">
                  {worstFirst(links)
                    .slice(0, MAX_CARDS)
                    .map((link) => {
                      const at = link.down_since ?? link.last_state_change_at
                      return (
                        <li
                          key={link.id}
                          className={`space-y-2 rounded-lg border border-l-4 p-3 text-sm ${link.enabled ? EDGE[link.status] : EDGE.unknown}`}
                        >
                          <div className="flex items-start justify-between gap-2">
                            <Link to={`/links/${link.id}`} className="min-w-0 font-medium break-words hover:underline">
                              {link.name}
                            </Link>
                            <PathBadge status={link.status} enabled={link.enabled} />
                          </div>
                          {link.enabled && at && (
                            <p className="text-xs text-muted-foreground tabular-nums">
                              {stamp(at)}, {duration(now - Date.parse(at))}
                            </p>
                          )}
                          {link.maintenance_until && <MaintenanceBadge until={link.maintenance_until} />}
                        </li>
                      )
                    })}
                </ul>
                {links.length > MAX_CARDS && (
                  <Link to="/links" className="mt-3 inline-block text-sm hover:underline">
                    Lihat semua {links.length} jalur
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

export function PopStatus({ pops }: { pops: Summary['pops'] }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Status POP</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        {pops.items.length === 0 ? (
          <EmptyState title="Belum ada POP" />
        ) : (
          <ul className="max-h-72 divide-y overflow-y-auto text-sm">
            {pops.items.map((pop) => (
              <li key={pop.id} className="flex items-center justify-between gap-2 py-2">
                <span className="min-w-0">
                  <span className="block truncate font-medium">{pop.name}</span>
                  <span className="text-xs text-muted-foreground">
                    {pop.devices_up} dari {pop.devices} perangkat up
                  </span>
                </span>
                <PopBadge status={pop.status} />
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  )
}

const COMPONENT: Record<string, string> = {
  worker: 'Pemantau (worker)',
  trap_receiver: 'Penerima trap',
  syslog_collector: 'Penerima syslog',
  vpn_gateway: 'Gateway VPN',
  disk: 'Disk server',
  backup: 'Backup database',
}

const TONE = {
  good: { icon: CircleCheck, color: 'text-green-700 dark:text-green-400' },
  warn: { icon: TriangleAlert, color: 'text-amber-700 dark:text-amber-400' },
  bad: { icon: CircleX, color: 'text-red-700 dark:text-red-400' },
}

interface PartState {
  tone: keyof typeof TONE
  text: string
  note?: string
}

/** Hanya `berjalan` bila ada kanal aktif dan semuanya sudah diperiksa siap. */
function gatewayState({ gateways, gateways_down, gateways_unchecked }: Summary['notifications']): PartState {
  if (gateways === 0) return { tone: 'warn', text: 'belum ada kanal', note: 'gangguan tidak dikirim ke WhatsApp/Telegram' }
  if (gateways_down > 0) return { tone: 'bad', text: 'bermasalah', note: `${gateways_down} tidak siap` }
  if (gateways_unchecked > 0) return { tone: 'warn', text: 'belum diperiksa' }
  return { tone: 'good', text: 'berjalan' }
}

function sirenState({ sirens_down, sirens_unchecked }: Summary['notifications']): PartState {
  if (sirens_down > 0) return { tone: 'bad', text: 'relay tidak menjawab', note: 'sirine tidak akan berbunyi' }
  if (sirens_unchecked > 0) return { tone: 'warn', text: 'belum diperiksa' }
  return { tone: 'good', text: 'siap' }
}

/** Bagian NMS sendiri. Bila mati, status lain di halaman ini bisa sudah usang. */
function partState(part: Summary['system'][number]): PartState {
  const { component, status, last_heartbeat_at: last } = part
  if (component === 'disk') {
    const note = `sisa ${bytes(part.free_bytes ?? 0)} dari ${bytes(part.total_bytes ?? 0)}`
    if (status === 'ok') return { tone: 'good', text: 'cukup', note }
    return status === 'degraded' ? { tone: 'warn', text: 'mulai penuh', note } : { tone: 'bad', text: 'hampir penuh', note }
  }
  if (component === 'backup') {
    const note = last ? `terakhir berhasil ${ago(last)}` : 'belum pernah berhasil'
    return status === 'ok' ? { tone: 'good', text: 'berhasil', note } : { tone: 'bad', text: 'gagal atau tidak berjalan', note }
  }
  if (status === 'ok') return { tone: 'good', text: 'berjalan' }
  if (status === 'degraded' && part.logs_full) {
    return { tone: 'warn', text: 'dibatasi', note: 'ukuran log mencapai batas; hanya error dan status port yang disimpan' }
  }
  return { tone: 'bad', text: 'bermasalah', note: last ? `tanda terakhir ${ago(last)}` : 'belum pernah berjalan' }
}

export function SystemStatus({ data }: { data: Summary }) {
  const rows: (PartState & { label: string })[] = data.system.map((part) => ({
    label: COMPONENT[part.component] ?? part.component,
    ...partState(part),
  }))
  rows.push({ label: 'Gateway notifikasi', ...gatewayState(data.notifications) })
  if (data.notifications.sirens > 0) rows.push({ label: 'Sirine', ...sirenState(data.notifications) })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Keadaan NMS</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <ul className="space-y-3 text-sm">
          {rows.map(({ label, tone, text, note }) => {
            const { icon: Icon, color } = TONE[tone]
            return (
              <li key={label} className="flex items-start gap-2">
                <Icon className={`mt-0.5 size-4 shrink-0 ${color}`} aria-hidden />
                <span>
                  {label}: {text}
                  {note && <span className="block text-xs text-muted-foreground">{note}</span>}
                </span>
              </li>
            )
          })}
        </ul>
      </CardContent>
    </Card>
  )
}

/** Kejadian yang lewat WebSocket. Riwayat lengkapnya ada di halaman Jalur dan Alert. */
export function Ticker() {
  const items = useTicker((s) => s.items)
  const links = useAllLinks().data
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Kejadian langsung</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        {items.length === 0 ? (
          <EmptyState icon={Radio} title="Belum ada kejadian">
            Perubahan jalur dan perangkat sejak halaman ini dibuka tampil di sini.
          </EmptyState>
        ) : (
          <ul className="max-h-72 divide-y overflow-y-auto text-sm" aria-live="polite">
            {items.map(({ key, at, event }) => (
              <li key={key} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2">
                <time dateTime={new Date(at).toISOString()} className="text-muted-foreground tabular-nums">
                  {stamp(at)}
                </time>
                {event.type === 'link_status' && (
                  <>
                    <PathBadge status={event.status} />
                    <Link to={`/links/${event.link_id}`} className="hover:underline">
                      {links?.find((l) => l.id === event.link_id)?.name ?? 'Jalur'}
                    </Link>
                  </>
                )}
                {event.type === 'device_status' && (
                  <>
                    <PathBadge status={event.status} />
                    <DeviceName id={event.device_id} />
                  </>
                )}
                {event.type === 'link_event' && (
                  <span>
                    <DeviceName id={event.device_id} /> melaporkan port {event.state} lewat {event.source}, sedang
                    diperiksa
                  </span>
                )}
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  )
}

function DeviceName({ id }: { id: string }) {
  const { data } = useQuery({
    queryKey: ['device', id],
    queryFn: async () => (await api.get<Device>(`/devices/${id}`)).data,
  })
  return (
    <Link to={`/devices/${id}`} className="hover:underline">
      {data?.name ?? 'Perangkat'}
    </Link>
  )
}
