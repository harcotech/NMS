import {
  CircleAlert,
  CircleCheck,
  CircleHelp,
  CircleMinus,
  CircleX,
  Info,
  type LucideIcon,
  NotebookPen,
  PowerOff,
  ShieldAlert,
  TriangleAlert,
  Wrench,
} from 'lucide-react'

import type { ReactNode } from 'react'

import { Badge } from '@/components/ui/badge'
import { stamp } from '@/lib/format'
import { useNow } from '@/lib/now'
import { certDays } from '@/lib/services'
import type { Delivery, Device, IpAddress, NetworkLink, OpticalStatus, Service, Severity } from '@/lib/api'

interface Look {
  icon: LucideIcon
  label: string
  className: string
}

export const GOOD =
  'border-green-700/30 bg-green-50 text-green-800 dark:border-green-400/30 dark:bg-green-400/10 dark:text-green-300'
export const BAD =
  'border-red-700/30 bg-red-50 text-red-800 dark:border-red-400/30 dark:bg-red-400/10 dark:text-red-300'
export const WARN =
  'border-amber-700/30 bg-amber-50 text-amber-900 dark:border-amber-400/30 dark:bg-amber-400/10 dark:text-amber-200'
const NOTE =
  'border-blue-700/30 bg-blue-50 text-blue-800 dark:border-blue-400/30 dark:bg-blue-400/10 dark:text-blue-300'
export const PLAIN = 'border-border bg-muted text-foreground'

/** Ikon dan teks selalu ada, jadi status tidak bergantung pada warna. */
function StatusBadge({ icon: Icon, label, className }: Look) {
  return (
    <Badge variant="outline" className={className}>
      <Icon aria-hidden />
      {label}
    </Badge>
  )
}

const DEVICE: Record<Device['status'], Look> = {
  up: { icon: CircleCheck, label: 'Up', className: GOOD },
  down: { icon: CircleX, label: 'Down', className: BAD },
  unknown: { icon: CircleHelp, label: 'Belum diketahui', className: PLAIN },
}

export function DeviceBadge({ device }: { device: Pick<Device, 'status' | 'enabled'> }) {
  if (!device.enabled) {
    return <StatusBadge icon={CircleMinus} label="Nonaktif" className={PLAIN} />
  }
  return <StatusBadge {...DEVICE[device.status]} />
}

export function AddressBadge({ item }: { item: Pick<IpAddress, 'state' | 'device_enabled'> }) {
  if (item.state === 'unrecorded') return <StatusBadge icon={CircleHelp} label="Belum dicatat" className={WARN} />
  if (item.state === 'recorded') return <StatusBadge icon={NotebookPen} label="Dicatat" className={NOTE} />
  if (!item.device_enabled) return <StatusBadge icon={CircleMinus} label="Pemantauan nonaktif" className={PLAIN} />
  return <StatusBadge icon={CircleCheck} label="Dipantau" className={GOOD} />
}

export function ServiceBadge({ service }: { service: Pick<Service, 'status' | 'enabled' | 'last_error'> }) {
  if (!service.enabled) return <StatusBadge icon={CircleMinus} label="Dijeda" className={PLAIN} />
  if (service.status === 'unknown') {
    const label = service.last_error ? 'Tidak bisa diperiksa' : 'Belum diperiksa'
    return <StatusBadge icon={CircleHelp} label={label} className={service.last_error ? WARN : PLAIN} />
  }
  return <StatusBadge {...DEVICE[service.status]} />
}

/** Sama dengan batas alert di worker. */
const CERT_WARNING_DAYS = 14
const CERT_CRITICAL_DAYS = 7

/** Hanya tampil bila sertifikatnya hampir habis. */
export function CertificateBadge({ service }: { service: Pick<Service, 'cert_expires_at' | 'ignore_tls'> }) {
  const days = certDays(service, useNow(60_000))
  if (days === null || days > CERT_WARNING_DAYS || service.ignore_tls) return null
  const label = days < 0 ? 'Sertifikat kedaluwarsa' : `Sertifikat habis dalam ${days} hari`
  return <StatusBadge icon={ShieldAlert} label={label} className={days <= CERT_CRITICAL_DAYS ? BAD : WARN} />
}

const SEVERITY: Record<Severity, Look> = {
  critical: { icon: CircleAlert, label: 'Kritis', className: BAD },
  warning: { icon: TriangleAlert, label: 'Peringatan', className: WARN },
  info: { icon: Info, label: 'Info', className: PLAIN },
}

export function SeverityBadge({ severity }: { severity: Severity }) {
  return <StatusBadge {...SEVERITY[severity]} />
}

/** Untuk daftar yang sempit: ikonnya saja, dan tingkatnya ditulis di `note`. */
export function SeverityRow({ severity, note, children }: { severity: Severity; note: string; children: ReactNode }) {
  const { icon: Icon, label, className } = SEVERITY[severity]
  return (
    <div className="flex items-start gap-2.5">
      <span className={`mt-0.5 rounded-md border p-1 ${className}`}>
        <Icon className="size-3.5" aria-hidden />
      </span>
      <div className="min-w-0">
        <p className="wrap-anywhere">{children}</p>
        <p className="text-xs text-muted-foreground">
          {label}, {note}
        </p>
      </div>
    </div>
  )
}

const PATH: Record<NetworkLink['status'], Look> = {
  up: DEVICE.up,
  down: DEVICE.down,
  degraded: { icon: TriangleAlert, label: 'Satu sisi down', className: WARN },
  unknown: DEVICE.unknown,
}

export function PathBadge({ status, enabled = true }: { status: NetworkLink['status']; enabled?: boolean }) {
  if (!enabled) return <StatusBadge icon={CircleMinus} label="Nonaktif" className={PLAIN} />
  return <StatusBadge {...PATH[status]} />
}

/** POP memakai status yang sama, tetapi artinya sebagian bermasalah. */
export function PopBadge({ status }: { status: NetworkLink['status'] }) {
  if (status === 'degraded') return <StatusBadge {...PATH.degraded} label="Terganggu" />
  return <StatusBadge {...PATH[status]} />
}

export function OpticalBadge({ status, rx }: { status: OpticalStatus; rx: number | null }) {
  if (status === 'ok') return <StatusBadge icon={CircleCheck} label="Aman" className={GOOD} />
  if (status !== 'unknown') return <StatusBadge {...SEVERITY[status]} />
  const label = rx == null ? 'RX tidak dilaporkan' : 'Batas belum diisi'
  return <StatusBadge icon={CircleHelp} label={label} className={PLAIN} />
}

const DELIVERY: Record<Delivery, Look> = {
  pending: { icon: Info, label: 'Antre', className: PLAIN },
  sent: { icon: CircleCheck, label: 'Terkirim', className: GOOD },
  failed: { icon: TriangleAlert, label: 'Akan diulang', className: WARN },
  dead: { icon: CircleX, label: 'Tidak terkirim', className: BAD },
  skipped: { icon: Info, label: 'Dilewati', className: PLAIN },
}

export function DeliveryBadge({ status }: { status: Delivery }) {
  return <StatusBadge {...DELIVERY[status]} />
}

/** Keadaan gateway atau bagian NMS sendiri; `null` bila belum pernah diperiksa. */
export function HealthBadge({ ok }: { ok: boolean | null }) {
  if (ok === null) return <StatusBadge icon={CircleHelp} label="Belum diperiksa" className={PLAIN} />
  return ok ? (
    <StatusBadge icon={CircleCheck} label="Siap" className={GOOD} />
  ) : (
    <StatusBadge icon={CircleX} label="Bermasalah" className={BAD} />
  )
}

export function MaintenanceBadge({ until }: { until: string }) {
  return <StatusBadge icon={Wrench} label={`Maintenance sampai ${stamp(until)}`} className={WARN} />
}

/** ifAdminStatus dan ifOperStatus menurut IF-MIB. */
const LINK: Record<number, string> = {
  2: 'Down',
  3: 'Testing',
  4: 'Tidak diketahui',
  5: 'Dormant',
  6: 'Tidak terpasang',
  7: 'Lapisan bawah down',
}

export function LinkBadge({ admin, oper, offUntil }: { admin: number | null; oper: number | null; offUntil?: string | null }) {
  // Dimatikan dari NMS. Status port baru terbaca pada polling berikutnya.
  if (offUntil) return <StatusBadge icon={PowerOff} label={`Dimatikan sampai ${stamp(offUntil)}`} className={WARN} />
  if (admin === 2) return <StatusBadge icon={CircleMinus} label="Dimatikan" className={PLAIN} />
  if (oper === 1) return <StatusBadge {...DEVICE.up} />
  const label = oper == null ? 'Tidak ada data' : (LINK[oper] ?? `Status ${oper}`)
  return <StatusBadge icon={CircleX} label={label} className={PLAIN} />
}
