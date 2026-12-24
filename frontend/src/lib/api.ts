import axios, { AxiosError, type InternalAxiosRequestConfig } from 'axios'

import { useAuth } from '@/lib/auth'

// Tipe mengikuti kontrak di Docs/api.md.

export type Role = 'admin' | 'operator' | 'viewer'
export type DeviceStatus = 'unknown' | 'up' | 'down'
export type Severity = 'info' | 'warning' | 'critical'
export type AlertStatus = 'open' | 'acknowledged' | 'resolved'
export type SnmpVersion = 'v2c' | 'v3'

export interface CurrentUser {
  id: string
  username: string
  email: string
  role: Role
}

export interface Session {
  access_token: string
  token_type: 'Bearer'
  expires_in: number
  user: CurrentUser
}

export interface Page<T> {
  items: T[]
  total: number
}

export interface User extends CurrentUser {
  is_active: boolean
  created_at: string
  updated_at: string
}

export const AUTH_PROTOCOLS = ['sha256', 'sha512', 'sha384', 'sha224', 'sha1', 'md5'] as const
export const PRIV_PROTOCOLS = ['aes128', 'aes192', 'aes256', 'aes192c', 'aes256c', 'des'] as const
export type AuthProtocol = (typeof AUTH_PROTOCOLS)[number]
export type PrivProtocol = (typeof PRIV_PROTOCOLS)[number]

export interface SnmpSummary {
  version: SnmpVersion
  has_community: boolean
  username: string | null
  security_level: 'noAuthNoPriv' | 'authNoPriv' | 'authPriv' | null
  auth_protocol: AuthProtocol | null
  has_auth_password: boolean
  priv_protocol: PrivProtocol | null
  has_priv_password: boolean
}

export type SnmpInput =
  | { version: 'v2c'; community: string }
  | {
      version: 'v3'
      username: string
      auth?: { protocol: AuthProtocol; password: string }
      privacy?: { protocol: PrivProtocol; password: string }
    }

export interface Device {
  id: string
  name: string
  hostname_or_ip: string
  vendor: string | null
  model: string | null
  snmp_port: number
  poll_interval_sec: number
  enabled: boolean
  status: DeviceStatus
  sys_descr: string | null
  sys_object_id: string | null
  sys_uptime_cs: number | null
  sys_name: string | null
  sys_location: string | null
  sys_contact: string | null
  last_polled_at: string | null
  last_seen_at: string | null
  created_at: string
  updated_at: string
  snmp: SnmpSummary
}

export interface DeviceInput {
  name: string
  hostname_or_ip: string
  vendor: string | null
  model: string | null
  snmp_port: number
  poll_interval_sec: number
  enabled: boolean
  snmp: SnmpInput
}

export interface SnmpTestResult {
  success: boolean
  duration_ms: number
  system?: { descr: string | null; name: string | null }
  error?: { code: string; message: string }
}

export interface Interface {
  id: string
  device_id: string
  if_index: number
  if_name: string | null
  if_descr: string | null
  if_alias: string | null
  mac_address: string | null
  speed_bps: number | null
  admin_status: number | null
  oper_status: number | null
  is_monitored: boolean
  last_seen_at: string | null
  latest: {
    collected_at: string | null
    rx_bps: number | null
    tx_bps: number | null
    rx_errors: number | null
    tx_errors: number | null
    rx_discards: number | null
    tx_discards: number | null
  }
}

export type Bucket = '1m' | '5m' | '1h' | '1d'

export interface InterfacePoint {
  at: string
  rx_bps: number | null
  tx_bps: number | null
  rx_bps_max: number | null
  tx_bps_max: number | null
  errors: number | null
  discards: number | null
  up_percent: number | null
}

export interface Series<T> {
  from: string
  to: string
  bucket: Bucket
  points: T[]
}

export interface Alert {
  id: string
  device_id: string
  device_name: string
  interface_id: string | null
  if_name: string | null
  rule_type: string
  severity: Severity
  status: AlertStatus
  message: string
  triggered_at: string
  acknowledged_by: string | null
  acknowledged_at: string | null
  resolved_at: string | null
}

export interface Summary {
  devices: { total: number; up: number; down: number; unknown: number; disabled: number }
  active_alerts: Record<Severity, number>
  traffic: { rx_bps: number; tx_bps: number }
  top_interfaces: {
    interface_id: string
    device_id: string
    device_name: string
    if_index: number
    if_name: string | null
    if_alias: string | null
    speed_bps: number
    rx_bps: number
    tx_bps: number
    utilization_percent: number
  }[]
}

export interface AvailabilityReport {
  from: string
  to: string
  items: {
    device_id: string
    device_name: string
    hostname_or_ip: string
    availability_percent: number | null
    samples: number
    first_sample_at: string | null
    outages: number
    rtt_ms: number | null
  }[]
}

interface ErrorBody {
  error?: { code: string; message: string; fields?: Record<string, string> }
}

export const api = axios.create({ baseURL: '/api/v1', timeout: 30_000 })

type Retriable = InternalAxiosRequestConfig & { retried?: boolean }

api.interceptors.request.use((config) => {
  const token = useAuth.getState().token
  if (token) config.headers.Authorization = `Bearer ${token}`
  return config
})

api.interceptors.response.use(undefined, async (error: unknown) => {
  if (!(error instanceof AxiosError) || error.response?.status !== 401) throw error
  const config = error.config as Retriable | undefined
  // Login dan refresh yang ditolak adalah jawaban akhir; permintaan lain diulang satu kali saja.
  const final = ['/auth/login', '/auth/refresh', '/auth/logout'].includes(config?.url ?? '')
  if (!config || config.retried || final) throw error
  if (!(await refresh())) throw error
  return api({ ...config, retried: true } as Retriable)
})

let refreshing: Promise<boolean> | undefined

/**
 * Tukar cookie refresh dengan sesi baru. `false` berarti harus login lagi.
 *
 * Token yang ditukar dua kali membuat server menutup semua sesi user, jadi hanya boleh ada satu
 * penukaran pada satu waktu: `refreshing` di tab ini, Web Locks antartab.
 */
export function refresh(): Promise<boolean> {
  refreshing ??= exclusive(async () => {
    try {
      const { data } = await api.post<Session>('/auth/refresh')
      useAuth.getState().signIn(data)
      return true
    } catch (error) {
      if (!(error instanceof AxiosError) || error.response?.status !== 401) throw error
      useAuth.getState().signOut()
      return false
    }
  }).finally(() => {
    refreshing = undefined
  })
  return refreshing
}

function exclusive<T>(work: () => Promise<T>): Promise<T> {
  // Web Locks hanya ada di HTTPS atau localhost.
  return 'locks' in navigator ? navigator.locks.request('nms-refresh', work) : work()
}

/** Pesan untuk ditampilkan ke pengguna. */
export function errorMessage(error: unknown): string {
  if (!(error instanceof AxiosError)) return 'Terjadi kesalahan di aplikasi.'
  if (!error.response) return 'Server tidak bisa dihubungi.'
  if (error.response.status === 403) return 'Anda tidak punya akses untuk tindakan ini.'
  const detail = (error.response.data as ErrorBody | undefined)?.error
  return detail ? sentence(detail.message) : `Server menjawab dengan kesalahan ${error.response.status}.`
}

/** Pesan per field dari validasi server (422). */
export function fieldErrors(error: unknown): Record<string, string> {
  if (!(error instanceof AxiosError)) return {}
  return (error.response?.data as ErrorBody | undefined)?.error?.fields ?? {}
}

function sentence(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1) + (text.endsWith('.') ? '' : '.')
}
