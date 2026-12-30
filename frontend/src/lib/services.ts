import type { ProbeKind, Service, ServiceKind } from '@/lib/api'
import { number } from '@/lib/format'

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

export function endpoint({ kind, target, port, device_name, probe_kind, probe_host }: Endpoint): string {
  if (kind === 'netwatch') {
    const what = probe_kind && probe_host ? probeTarget(probe_kind, probe_host) : target
    return `${what} dari ${device_name}`
  }
  if (kind !== 'tcp') return target
  return target.includes(':') ? `[${target}]:${port}` : `${target}:${port}`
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
