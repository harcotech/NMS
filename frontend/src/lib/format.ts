import { formatDistanceToNow } from 'date-fns'
import { id } from 'date-fns/locale'

import type { Alert, AlertStatus, Device } from '@/lib/api'

const NONE = '-'

export const ALERT_STATUS: Record<AlertStatus, string> = {
  open: 'Terbuka',
  acknowledged: 'Diakui',
  resolved: 'Selesai',
}

export function alertUrl({ device_id, service_id }: Pick<Alert, 'device_id' | 'service_id'>): string {
  return service_id ? `/services/${service_id}` : `/devices/${device_id}`
}

export function bps(value: number | null | undefined): string {
  if (value == null) return NONE
  const units = ['bps', 'Kbps', 'Mbps', 'Gbps', 'Tbps']
  let scaled = value
  let unit = 0
  while (scaled >= 1000 && unit < units.length - 1) {
    scaled /= 1000
    unit += 1
  }
  const digits = unit === 0 || scaled >= 100 ? 0 : 1
  return `${number(scaled, digits)} ${units[unit]}`
}

export function latency(ms: number | null | undefined): string {
  return ms == null ? NONE : `${number(ms, ms < 10 ? 1 : 0)} ms`
}

export function bytes(value: number): string {
  const units = ['B', 'kB', 'MB', 'GB', 'TB']
  const unit = value < 1 ? 0 : Math.min(units.length - 1, Math.floor(Math.log(value) / Math.log(1024)))
  return `${number(value / 1024 ** unit, unit === 0 ? 0 : 1)} ${units[unit]}`
}

export function number(value: number, digits = 0): string {
  return value.toLocaleString('id-ID', { maximumFractionDigits: digits })
}

export function ago(iso: string | null): string {
  return iso ? formatDistanceToNow(new Date(iso), { addSuffix: true, locale: id }) : NONE
}

type Moment = string | number | null | undefined

function zoned(timeZone: string) {
  return new Intl.DateTimeFormat('id-ID', {
    timeZone,
    day: 'numeric',
    month: 'short',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hourCycle: 'h23',
    timeZoneName: 'short',
  })
}

let formatter = zoned('Asia/Jakarta')

/** `APP_TIMEZONE` milik server. */
export function setTimeZone(name: string) {
  if (formatter.resolvedOptions().timeZone !== name) formatter = zoned(name)
}

function pieces(value: string | number) {
  const parts = formatter.formatToParts(new Date(value))
  const get = (type: Intl.DateTimeFormatPartTypes) => parts.find((p) => p.type === type)?.value ?? ''
  return {
    day: `${get('day')} ${get('month')}`,
    year: get('year'),
    minute: `${get('hour')}:${get('minute')}`,
    second: get('second'),
    zone: get('timeZoneName'),
  }
}

/** `25 Des 2026 10:15` */
export function dateTime(value: Moment): string {
  if (value == null) return NONE
  const { day, year, minute } = pieces(value)
  return `${day} ${year} ${minute}`
}

/** `25 Des 2026` */
export function date(value: string | number): string {
  const { day, year } = pieces(value)
  return `${day} ${year}`
}

/** `10:15:42 WIB` */
export function clock(value: string | number): string {
  const { minute, second, zone } = pieces(value)
  return `${minute}:${second} ${zone}`
}

/** `25 Des 10:15:42 WIB` */
export function stamp(value: Moment): string {
  if (value == null) return NONE
  const { day, minute, second, zone } = pieces(value)
  return `${day} ${minute}:${second} ${zone}`
}

function wallClock(value: string | number | Date): number[] {
  const { timeZone } = formatter.resolvedOptions()
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone,
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    second: 'numeric',
    hourCycle: 'h23',
  }).formatToParts(new Date(value))
  const get = (type: Intl.DateTimeFormatPartTypes) => Number(parts.find((p) => p.type === type)?.value)
  return [get('year'), get('month'), get('day'), get('hour'), get('minute'), get('second')]
}

/** Untuk CSV: `2026-12-25 10:15`, jam server, bisa diurutkan dan dibaca aplikasi spreadsheet. */
export function sortable(value: string | number | Date): string {
  const [year, ...rest] = wallClock(value)
  const [month, day, hour, minute] = rest.map((part) => String(part).padStart(2, '0'))
  return `${year}-${month}-${day} ${hour}:${minute}`
}

/** Singkatan zona server saat itu, misalnya `WIB`. */
export function zoneName(value: string | number): string {
  return pieces(value).zone
}

/** Tanggal 1 pukul 00.00 di zona server, `back` bulan sebelum `now`. */
export function monthStart(now: Date, back = 0): Date {
  const [year = 0, month = 1] = wallClock(now)
  const wall = Date.UTC(year, month - 1 - back, 1)
  let at = wall
  // Selisih ke UTC bisa berbeda di sekitar pergantian jam musim panas, jadi dihitung dua kali.
  for (let pass = 0; pass < 2; pass += 1) {
    const [y = 0, m = 1, d = 1, hour = 0, minute = 0, second = 0] = wallClock(at)
    at += wall - Date.UTC(y, m - 1, d, hour, minute, second)
  }
  return new Date(at)
}

/** Label sumbu grafik. Pergantian hari ditulis tanggalnya; rentang berhari-hari memuat keduanya. */
export function axisTime(value: number, days: boolean): string {
  const { day, minute } = pieces(value)
  if (minute === '00:00') return day
  return days ? `${day}\n${minute}` : minute
}

/** Dua satuan terbesar, misalnya `2 jam 5 menit`. */
export function duration(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  const parts: [number, string][] = [
    [Math.floor(seconds / 86_400), 'hari'],
    [Math.floor((seconds % 86_400) / 3600), 'jam'],
    [Math.floor((seconds % 3600) / 60), 'menit'],
    [seconds % 60, 'detik'],
  ]
  const first = parts.findIndex(([count]) => count > 0)
  if (first < 0) return '0 detik'
  return parts
    .slice(first, first + 2)
    .filter(([count]) => count > 0)
    .map(([count, unit]) => `${count} ${unit}`)
    .join(' ')
}

/** Port hanya ditulis bila bukan bawaan SNMP. */
export function address(device: Pick<Device, 'hostname_or_ip' | 'snmp_port'>): string {
  const { hostname_or_ip: host, snmp_port: port } = device
  if (port === 161) return host
  return host.includes(':') ? `[${host}]:${port}` : `${host}:${port}`
}

/** Nama port beserta keterangan yang ditulis di perangkatnya, mis. `sfp1 - Arah POP A`. */
export function portLabel(port: {
  if_index: number
  if_name: string | null
  if_descr?: string | null
  if_alias: string | null
}): string {
  return [port.if_name ?? port.if_descr ?? `#${port.if_index}`, port.if_alias].filter(Boolean).join(' - ')
}

export function dbm(value: number | null | undefined): string {
  return value == null ? NONE : `${number(value, 1)} dBm`
}

/** `sysUpTime` dalam perseratus detik. */
export function uptime(centiseconds: number | null): string {
  if (centiseconds == null) return NONE
  const minutes = Math.floor(centiseconds / 6000)
  const days = Math.floor(minutes / 1440)
  const hours = Math.floor((minutes % 1440) / 60)
  return [days && `${days} hari`, hours && `${hours} jam`, `${minutes % 60} menit`]
    .filter(Boolean)
    .join(' ')
}
