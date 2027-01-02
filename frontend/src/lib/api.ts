import axios, { AxiosError, type InternalAxiosRequestConfig } from 'axios'

import { useAuth } from '@/lib/auth'

// Tipe mengikuti kontrak di Docs/api.md.

export type Role = 'admin' | 'operator' | 'viewer' | 'technician'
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
  pop_id: string | null
  pop_name: string | null
  /** `null` bila tidak sedang maintenance. */
  maintenance_until: string | null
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
  health: DeviceHealth
  snmp: SnmpSummary
}

/** Nilai `null` berarti tidak ada pembacaan terbaru. Batas `null` berarti tidak diperiksa. */
export interface DeviceHealth {
  /** Pernah melaporkan CPU atau RAM. */
  reports_load: boolean
  reports_temperature: boolean
  cpu_percent: number | null
  memory_percent: number | null
  /** Sensor terpanas di luar modul SFP. */
  temperature_c: number | null
  cpu_limit: number | null
  memory_limit: number | null
  temperature_limit: number | null
}

export interface DevicePoint {
  at: string
  availability_percent: number
  rtt_ms: number | null
  rtt_ms_max: number | null
  cpu_percent: number | null
  cpu_percent_max: number | null
  memory_percent: number | null
  memory_percent_max: number | null
  temperature_c: number | null
  temperature_c_max: number | null
}

export interface DeviceInput {
  name: string
  hostname_or_ip: string
  vendor: string | null
  model: string | null
  snmp_port: number
  poll_interval_sec: number
  enabled: boolean
  pop_id?: string | null
  snmp: SnmpInput
}

export interface Pop {
  id: string
  name: string
  code: string | null
  location: string | null
  notes: string | null
  device_count: number
  created_at: string
  updated_at: string
}

/** Jaringan yang didokumentasikan, /24 sampai /30. */
export interface IpNetwork {
  id: string
  cidr: string
  name: string
  notes: string | null
}

/** `unrecorded`: hanya terlihat aktif di jaringan, belum ada catatannya. */
export type AddressState = 'monitored' | 'recorded' | 'unrecorded'

/** Alamat yang terpakai. Yang tidak tercantum berarti kosong. */
export interface IpAddress {
  address: string
  state: AddressState
  /** Juga bisa terisi untuk perangkat yang dipantau: di sanalah catatannya. */
  record_id: string | null
  device_id: string | null
  device_enabled: boolean | null
  name: string | null
  kind: string | null
  pop_id: string | null
  pop_name: string | null
  notes: string | null
  mac: string | null
  seen_at: string | null
}

/** Port yang boleh dimatikan dari NMS, dan kapan menyala lagi sendiri bila sedang dimatikan. */
export interface PortControl {
  controllable: boolean
  off_until: string | null
}

export interface PortControlSettings {
  blocked: 'unsupported' | 'not_vpn' | null
  site_commands: string | null
  user_commands: string | null
  login: { username: string; verified: boolean; tested_at: string | null; test_error: string | null } | null
  minutes: number
  ports: {
    interface_id: string
    name: string
    alias: string | null
    is_sfp: boolean
    link_name: string | null
    oper_status: number | null
    controllable: boolean
  }[]
}

export interface PortAnswer {
  success: boolean
  message: string | null
  off_until: string | null
}

export interface LinkSide extends PortControl {
  pop_id: string | null
  pop_name: string | null
  device_id: string
  device_name: string
  interface_id: string
  if_index: number
  if_name: string | null
  if_alias: string | null
  oper_status: number | null
}

export interface NetworkLink {
  id: string
  name: string
  a: LinkSide
  b: LinkSide
  status: 'up' | 'down' | 'degraded' | 'unknown'
  notify_mode: 'both_down_only' | 'any_side_down'
  enabled: boolean
  down_since: string | null
  last_state_change_at: string | null
  /** `null` bila tidak sedang maintenance. */
  maintenance_until: string | null
  created_at: string
  updated_at: string
}

export interface SnmpTestResult {
  success: boolean
  duration_ms: number
  system?: { descr: string | null; name: string | null }
  error?: { code: string; message: string }
}

export interface Interface extends PortControl {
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
  is_sfp: boolean
  last_state_change_at: string | null
  optics: {
    rx_power_dbm: number | null
    tx_power_dbm: number | null
    /** Suhu modulnya, bukan suhu perangkat. */
    temperature_c: number | null
    /** `null` bila port ini belum pernah melaporkan SFP. */
    optical_status: OpticalStatus | null
  }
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

export type OpticalStatus = 'ok' | 'warning' | 'critical' | 'unknown'

/** Tanpa alamat dan pengaturan SNMP, karena juga dibaca teknisi. */
export interface BoardDevice {
  id: string
  name: string
  pop_name: string | null
  status: DeviceStatus
  last_seen_at: string | null
  maintenance_until: string | null
  health: DeviceHealth
}

/** ONU di satu port PON. Juga dibaca teknisi. */
export interface Pon {
  device_id: string
  device_name: string
  /** Selain `up`, isinya keadaan terakhir yang terbaca. */
  device_status: DeviceStatus
  name: string
  interface_id: string | null
  oper_status: number | null
  total: number
  online: number
  /** `since` kosong: sudah offline sejak pertama dipantau. */
  offline: { number: number; since: string | null }[]
}

/** Nilai `null` berarti tidak dilaporkan perangkat. */
export interface OpticsSnapshot {
  status: OpticalStatus
  sfp_vendor: string | null
  sfp_part_number: string | null
  sfp_serial: string | null
  wavelength_nm: number | null
  temperature_c: number | null
  voltage_v: number | null
  tx_bias_ma: number | null
  tx_power_dbm: number | null
  rx_power_dbm: number | null
  rx_warn_low_dbm: number | null
  rx_crit_low_dbm: number | null
  updated_at: string
}

export interface OpticsPoint {
  at: string
  rx_power_dbm: number | null
  rx_power_dbm_min: number | null
  tx_power_dbm: number | null
  temperature_c: number | null
}

export type InterfaceOptics = Series<OpticsPoint> & { snapshot: OpticsSnapshot | null }

export interface OpticsPort {
  interface_id: string
  if_index: number
  if_name: string | null
  if_alias: string | null
  oper_status: number | null
  /** Tersambung, atau dipakai sebuah jalur. */
  is_active: boolean
  device_id: string
  device_name: string
  poll_interval_sec: number
  pop_name: string | null
  snapshot: OpticsSnapshot
}

/** RX normal satu port, dan batas yang diusulkan darinya. */
export interface OpticsNormal {
  interface_id: string
  port: string
  if_alias: string | null
  device_name: string
  rx_power_dbm: number | null
  has_limits: boolean
  readings: number
  normal_dbm: number | null
  suggestion: { rx_warn_low_dbm: number; rx_crit_low_dbm: number } | null
  unsuggested: 'few_readings' | 'near_minimum' | null
}

export interface LinkEvent {
  id: number
  at: string
  status: NetworkLink['status']
  a_state: string
  b_state: string
  source: string
}

export interface StatusChange {
  at: string
  status: NetworkLink['status']
}

/** Perubahan status semua jalur aktif, urut waktu. */
export interface LinkHistory {
  from: string
  to: string
  links: { id: string; name: string; changes: StatusChange[] }[]
}

/** Jumlah semua interface yang dipantau. */
export interface TrafficPoint {
  at: string
  rx_bps: number
  tx_bps: number
  rx_bps_max: number
  tx_bps_max: number
}

export interface CursorPage<T> {
  items: T[]
  next_cursor: string | null
}

export interface DeviceLog {
  id: number
  device_id: string | null
  device_name: string | null
  pop_name: string | null
  source_ip: string
  severity: number | null
  app_name: string | null
  message: string
  event: 'link_down' | 'link_up' | null
  source_timestamp: string | null
  received_at: string
}

export type LogPage = CursorPage<DeviceLog> & { from: string; to: string }

export interface Channel {
  id: string
  name: string
  provider: 'waha' | 'telegram' | 'shelly'
  session: string | null
  target: string
  has_base_url: boolean
  has_secret: boolean
  min_severity: Severity
  is_fallback: boolean
  enabled: boolean
  /** Diatur lewat `.env`, jadi tidak bisa diubah di web. */
  from_env: boolean
  healthy: boolean | null
  health_detail: string | null
  health_checked_at: string | null
  /** Hanya untuk `shelly`. */
  siren: Siren | null
}

export type SirenTrigger = 'link_down' | 'device_down' | 'service_down' | 'interface_down'

export interface Siren {
  /** Nomor keluaran relay, mulai dari 0. */
  output: number
  seconds: number
  triggers: SirenTrigger[]
  /** Jam tenang menurut zona waktu server, `HH:MM`. */
  quiet_from: string | null
  quiet_to: string | null
}

/** `skipped`: sengaja tidak dikirim, mis. sirine di jam tenang. */
export type Delivery = 'pending' | 'sent' | 'failed' | 'dead' | 'skipped'

export interface OutboxMessage {
  id: number
  channel_id: string
  channel_name: string
  text: string | null
  status: Delivery
  attempts: number
  last_error: string | null
  next_retry_at: string
  created_at: string
  sent_at: string | null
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

/** Alert berasal dari perangkat atau dari layanan. */
export interface Alert {
  id: string
  device_id: string | null
  device_name: string | null
  service_id: string | null
  service_name: string | null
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

export interface StatusCounts {
  total: number
  up: number
  down: number
  unknown: number
  disabled: number
}

export type ServiceKind = 'http' | 'tcp' | 'ping' | 'netwatch'
export type ProbeKind = 'simple' | 'icmp' | 'tcp' | 'http' | 'https' | 'dns' | 'other'

/** Netwatch yang terbaca di satu MikroTik. */
export interface NetwatchProbe {
  key: string
  kind: ProbeKind
  host: string
  status: 'up' | 'down' | 'unknown'
  /** Namanya dipakai beberapa Netwatch, jadi tidak bisa dipilih. */
  ambiguous: boolean
  service_id: string | null
}

export interface NetwatchRouter {
  id: string
  name: string
  probes: NetwatchProbe[]
}

export interface Beat {
  at: string
  ok: boolean
  latency_ms: number | null
}

/** Website, port, atau ping yang diperiksa dari server NMS, atau Netwatch yang diperiksa MikroTik. */
export interface Service {
  id: string
  name: string
  kind: ServiceKind
  target: string
  port: number | null
  keyword: string | null
  expected_status: number | null
  ignore_tls: boolean
  interval_sec: number
  timeout_sec: number
  retries: number
  enabled: boolean
  status: 'up' | 'down' | 'unknown'
  status_since: string | null
  last_checked_at: string | null
  last_latency_ms: number | null
  /** Hanya dari Netwatch jenis icmp. */
  last_loss_percent: number | null
  last_error: string | null
  cert_expires_at: string | null
  /** Hanya untuk `netwatch`. */
  device_id: string | null
  device_name: string | null
  probe_kind: ProbeKind | null
  probe_host: string | null
  /** Persen pemeriksaan yang berhasil. */
  uptime_24h: number | null
  uptime_7d: number | null
  uptime_30d: number | null
  /** Paling lama lebih dulu. */
  recent: Beat[]
}

export interface CheckPoint {
  at: string
  latency_ms: number | null
  latency_ms_max: number | null
  loss_percent: number | null
  loss_percent_max: number | null
  uptime_percent: number
  failures: number
}

export interface BoardPoint {
  at: string
  latency_ms: number | null
  checks: number
  failures: number
}

/** Layanan aktif di dashboard, yang down lebih dulu. */
export interface BoardService {
  id: string
  name: string
  status: Service['status']
  status_since: string | null
  last_latency_ms: number | null
  last_error: string | null
  interval_sec: number
  /** Waktu responsnya diukur. */
  timed: boolean
  points: BoardPoint[]
}

export interface ServiceBoard {
  from: string
  to: string
  bucket: Bucket
  /** Semua layanan aktif, termasuk yang tidak muat di `services`. */
  total: number
  services: BoardService[]
}

export interface Summary {
  /** Zona waktu server, supaya jam di web sama dengan di pesan WhatsApp. */
  timezone: string
  pops: {
    total: number
    items: {
      id: string
      name: string
      status: NetworkLink['status']
      devices: number
      devices_up: number
      devices_down: number
      links_down: number
      links_degraded: number
    }[]
  }
  links: { total: number; up: number; down: number; degraded: number; unknown: number; disabled: number }
  optical_warnings: { critical: number; warning: number }
  system: {
    component: string
    status: string
    /** Untuk `backup`: backup terakhir yang berhasil. */
    last_heartbeat_at: string | null
    /** Hanya di `disk`. */
    free_bytes?: number
    total_bytes?: number
    /** Hanya di `syslog_collector`: ukuran log mencapai batas. */
    logs_full?: boolean
  }[]
  devices: StatusCounts
  services: StatusCounts
  active_alerts: Record<Severity, number>
  /** `gateways`: kanal yang aktif. Nol berarti gangguan tidak dikirim ke mana pun. */
  notifications: {
    failed: number
    dead: number
    gateways: number
    gateways_down: number
    gateways_unchecked: number
    sirens: number
    sirens_down: number
    sirens_unchecked: number
  }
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

/** `hidden`: baris lama yang sudah digantikan interface bernama sama. */
export type InterfaceList = Page<Interface> & { hidden: number }

export interface VpnServer {
  public_key: string
  /** `null` sampai diisi admin. */
  endpoint_host: string | null
  listen_port: number
  tunnel_cidr: string
  server_ip: string
  /** `null` bila gateway belum pernah berjalan. */
  gateway_status: 'ok' | 'degraded' | 'down' | null
  gateway_seen_at: string | null
  problems: string[]
}

export interface VpnPeer {
  id: string
  name: string
  public_key: string
  has_private_key: boolean
  tunnel_ip: string
  allowed_subnets: string[]
  enabled: boolean
  connected: boolean
  last_handshake_at: string | null
  /** Dari sudut pandang server, sejak gateway terakhir menyala. */
  rx_bytes: number
  tx_bytes: number
  config_exported_at: string | null
  config_exported_by: string | null
  created_at: string
  updated_at: string
}

export interface VpnConfig {
  format: 'wg' | 'mikrotik'
  sensitive: true
  has_private_key: boolean
  content: string
}

export interface UpdateStatus {
  /** `false` sampai deploy.sh yang mengenal fitur ini dijalankan di server. */
  available: boolean
  current: string | null
  /** Mis. `v1.0.2`. `null` untuk commit sebelum NMS bernomor versi. */
  current_version: string | null
  latest: string | null
  latest_version: string | null
  /** Versi yang masih dirakit GitHub, jadi belum bisa dipasang. */
  building: string | null
  commits: { id: string; version: string | null; at: string; subject: string }[]
  checked_at: string | null
  check_error: string | null
  requested_at: string | null
  run: {
    state: 'running' | 'success' | 'failed'
    started_at: string | null
    finished_at: string | null
    step: string | null
    error: string | null
    log: string[]
  } | null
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

/** Semua halaman sebuah daftar, untuk pilihan di formulir. */
export async function fetchAll<T>(url: string, filter: Record<string, unknown> = {}): Promise<T[]> {
  const items: T[] = []
  for (;;) {
    const params = { ...filter, limit: 200, offset: items.length }
    const { data } = await api.get<Page<T>>(url, { params })
    items.push(...data.items)
    if (data.items.length === 0 || items.length >= data.total) return items
  }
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
