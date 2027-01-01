import type { BoardPoint, BoardService, ProbeKind, Service, ServiceKind } from '@/lib/api'
import { number } from '@/lib/format'
import { longestGap } from '@/lib/series'
import type { Span } from '@/lib/timeline'

export const KIND: Record<ServiceKind, string> = {
  http: 'Website (HTTP/HTTPS)',
  tcp: 'Port TCP',
  ping: 'Ping',
  netwatch: 'Netwatch MikroTik',
}

const PROBE: Record<ProbeKind, string> = {
  simple: 'Ping',
  icmp: 'Ping',
  tcp: 'Port di',
  http: 'HTTP',
  https: 'HTTPS',
  dns: 'DNS untuk',
  other: 'Netwatch',
}

export function probeTarget(kind: ProbeKind, host: string): string {
  return `${PROBE[kind]} ${host}`
}

type Endpoint = Pick<Service, 'kind' | 'target' | 'port'> &
  Partial<Pick<Service, 'device_name' | 'probe_kind' | 'probe_host'>>

export function serviceTarget({ kind, target, port, probe_kind, probe_host }: Endpoint): string {
  if (kind === 'netwatch') return probe_kind && probe_host ? probeTarget(probe_kind, probe_host) : target
  if (kind !== 'tcp') return target
  return target.includes(':') ? `[${target}]:${port}` : `${target}:${port}`
}

/** Tujuan beserta router yang memeriksanya. */
export function endpoint(service: Endpoint): string {
  const target = serviceTarget(service)
  return service.kind === 'netwatch' ? `${target} dari ${service.device_name}` : target
}

/** Dibulatkan ke bawah, supaya gangguan sekecil apa pun tidak tampil sebagai 100%. */
export function percent(value: number | null): string {
  return value == null ? '-' : `${number(Math.floor(value * 100) / 100, 2)}%`
}

/** Packet loss. Dibulatkan ke atas, supaya loss sekecil apa pun tidak tampil sebagai 0%. */
export function loss(value: number | null): string {
  return value == null ? '-' : `${number(Math.ceil(value * 10) / 10, 1)}%`
}

const DAY_MS = 86_400_000

/** Sisa hari sertifikat; negatif bila sudah lewat. */
export function certDays(service: Pick<Service, 'cert_expires_at'>, now: number): number | null {
  if (!service.cert_expires_at) return null
  return Math.floor((Date.parse(service.cert_expires_at) - now) / DAY_MS)
}

/** Rentang gagal di grafik, digabung bila berdampingan. `step` adalah lebar satu bucket. */
export function outages(points: { at: string; failures: number }[], step: number): [number, number][] {
  const found: [number, number][] = []
  for (const point of points) {
    if (point.failures === 0) continue
    const start = Date.parse(point.at)
    const last = found.at(-1)
    if (last && start <= last[1]) last[1] = start + step
    else found.push([start, start + step])
  }
  return found
}

/** Jumlah pemeriksaan di rentang yang ditampilkan. */
export function tally(points: BoardPoint[]): { checks: number; failures: number; uptime: number | null } {
  const checks = points.reduce((sum, point) => sum + point.checks, 0)
  const failures = points.reduce((sum, point) => sum + point.failures, 0)
  return { checks, failures, uptime: checks === 0 ? null : (100 * (checks - failures)) / checks }
}

function verdict({ checks, failures }: BoardPoint): Span['status'] {
  if (failures === 0) return 'up'
  return failures === checks ? 'down' : 'degraded'
}

/** Pita waktu dari hasil per bucket. Jeda yang lebih lama dari jarak pemeriksaan tampil sebagai `unknown`. */
export function checkSpans(
  { points, interval_sec }: Pick<BoardService, 'points' | 'interval_sec'>,
  bucket: number,
  from: number,
  to: number,
): Span[] {
  const longest = longestGap(bucket, interval_sec)
  const list: Span[] = []
  const add = (status: Span['status'], start: number, end: number) => {
    if (end <= start) return
    const last = list.at(-1)
    if (last?.status === status) last.to = end
    else list.push({ status, since: start, from: start, to: end })
  }
  let covered = from
  points.forEach((point, index) => {
    const at = Date.parse(point.at)
    // Pemeriksaan pertama yang wajar jaraknya dari awal rentang tidak meninggalkan jeda.
    const start = index === 0 && at - from <= longest ? from : Math.max(at, covered)
    add('unknown', covered, start)
    const next = points[index + 1]
    const end = Math.min(at + longest, next ? Date.parse(next.at) : to, to)
    add(verdict(point), start, end)
    covered = Math.max(covered, end)
  })
  add('unknown', covered, to)
  return list
}
