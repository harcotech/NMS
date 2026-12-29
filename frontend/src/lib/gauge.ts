import type { OpticsPort, OpticsSnapshot } from '@/lib/api'

/** Ujung skala meter. Penerima SFP umumnya bekerja di antara keduanya; -40 dBm berarti tidak ada cahaya. */
export const GAUGE_MIN = -40
export const GAUGE_MAX = 0

export interface Zone {
  tone: 'bad' | 'warn' | 'good' | 'none'
  from: number
  to: number
}

const clamp = (value: number) => Math.min(GAUGE_MAX, Math.max(GAUGE_MIN, value))

/** Daerah merah, kuning, dan hijau menurut batas port itu. Tanpa batas, daerahnya tidak dinilai. */
export function zones({
  rx_warn_low_dbm: warn,
  rx_crit_low_dbm: critical,
}: Pick<OpticsSnapshot, 'rx_warn_low_dbm' | 'rx_crit_low_dbm'>): Zone[] {
  if (warn == null && critical == null) return [{ tone: 'none', from: GAUGE_MIN, to: GAUGE_MAX }]
  const red = critical == null ? GAUGE_MIN : clamp(critical)
  const yellow = warn == null ? red : clamp(warn)
  const all: Zone[] = [
    { tone: 'bad', from: GAUGE_MIN, to: red },
    { tone: 'warn', from: red, to: yellow },
    { tone: 'good', from: yellow, to: GAUGE_MAX },
  ]
  return all.filter((zone) => zone.to > zone.from)
}

/** Titik di busur setengah lingkaran, dari kiri ke kanan. */
export function onArc(value: number, radius: number): [number, number] {
  const angle = Math.PI * (1 - (clamp(value) - GAUGE_MIN) / (GAUGE_MAX - GAUGE_MIN))
  return [100 + radius * Math.cos(angle), 100 - radius * Math.sin(angle)]
}

/** Redaman dibaca tiap 5 menit, atau tiap polling bila intervalnya lebih panjang. */
export function isStale({ snapshot, poll_interval_sec }: OpticsPort): boolean {
  return Date.now() - Date.parse(snapshot.updated_at) > 3 * Math.max(300, poll_interval_sec) * 1000
}

const RANK = { critical: 0, warning: 1, ok: 2, unknown: 3 }

/**
 * Yang bermasalah lebih dulu, lalu yang paling dekat ke batasnya. Port yang down di belakang: tanpa kabel nilainya
 * selalu kritis, dan putusnya sudah punya alert sendiri.
 */
export function closestToLimit(ports: OpticsPort[]): OpticsPort[] {
  const margin = ({ snapshot: s }: OpticsPort) =>
    (s.rx_power_dbm ?? 0) - (s.rx_warn_low_dbm ?? s.rx_crit_low_dbm ?? GAUGE_MIN)
  return ports.toSorted(
    (a, b) =>
      Number(b.oper_status === 1) - Number(a.oper_status === 1) ||
      RANK[a.snapshot.status] - RANK[b.snapshot.status] ||
      margin(a) - margin(b),
  )
}
