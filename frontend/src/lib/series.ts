import type { Bucket, Series } from '@/lib/api'

export const BUCKET_MS: Record<Bucket, number> = {
  '1m': 60_000,
  '5m': 300_000,
  '1h': 3_600_000,
  '1d': 86_400_000,
}

/** Penjadwal worker bisa memberi jarak sampai seperempat interval lebih lama setelah polling terlambat. */
const LATE = 0.25

export interface ChartPoint {
  time: number
  rx: number | null
  tx: number | null
}

export interface Picked {
  rx: number | null
  tx: number | null
  /** Nilai RX terendah di dalam bucket, bila server mengirimnya. */
  rxMin?: number | null
}

export interface Stats {
  min: number | null
  avg: number | null
  max: number | null
  last: number | null
}

/** Ringkasan satu seri. `last` adalah nilai terakhir yang ada, bukan bucket terakhir yang mungkin kosong. */
export function stats(values: (number | null)[], lows: (number | null | undefined)[] = []): Stats {
  const present = values.filter((value) => value != null)
  if (present.length === 0) return { min: null, avg: null, max: null, last: null }
  return {
    min: Math.min(...present, ...lows.filter((value) => value != null)),
    avg: present.reduce((sum, value) => sum + value, 0) / present.length,
    max: Math.max(...present),
    last: present.at(-1) ?? null,
  }
}

/** Indeks titik yang waktunya paling dekat, atau -1 bila tidak ada titik. `times` harus urut naik. */
export function nearest(times: number[], time: number): number {
  const after = times.findIndex((at) => at >= time)
  if (after === -1) return times.length - 1
  return after > 0 && time - times[after - 1]! < times[after]! - time ? after - 1 : after
}

/** Titik tanpa tetangga tidak punya garis, jadi harus digambar sebagai lingkaran. */
export function isolated(points: ChartPoint[], index: number, key: 'rx' | 'tx'): boolean {
  return (
    points[index]?.[key] != null &&
    points[index - 1]?.[key] == null &&
    points[index + 1]?.[key] == null
  )
}

/** Jarak awal dua bucket yang masih wajar tanpa sampel yang hilang. */
export function longestGap(bucket: number, pollIntervalSec: number): number {
  // `at` adalah awal bucket, jadi dua sampel yang jaraknya wajar bisa tampak berjarak satu bucket lebih jauh.
  const spacing = Math.max(pollIntervalSec * 1000 * (1 + LATE), pollIntervalSec * 1000 + 10_000)
  return Math.ceil(spacing / bucket) * bucket
}

/**
 * Siapkan titik grafik. Bila jarak dua titik tidak mungkin terjadi tanpa sampel yang hilang, sisipkan titik kosong supaya garis terputus, bukan menyambung seolah ada data.
 */
export function chartPoints<T extends { at: string }>(
  series: Pick<Series<T>, 'bucket' | 'points'>,
  pollIntervalSec: number,
  pick: (point: T) => Picked,
): ChartPoint[] {
  const longest = longestGap(BUCKET_MS[series.bucket], pollIntervalSec)
  const points: ChartPoint[] = []
  for (const point of series.points) {
    const time = Date.parse(point.at)
    const before = points.at(-1)
    if (before && time - before.time > longest) {
      points.push({ time: (before.time + time) / 2, rx: null, tx: null })
    }
    const { rx, tx } = pick(point)
    points.push({ time, rx, tx })
  }
  return points
}
