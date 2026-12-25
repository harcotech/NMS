import type { Bucket, Series } from '@/lib/api'

const BUCKET_MS: Record<Bucket, number> = {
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

/** Titik tanpa tetangga tidak punya garis, jadi harus digambar sebagai lingkaran. */
export function isolated(points: ChartPoint[], index: number, key: 'rx' | 'tx'): boolean {
  return (
    points[index]?.[key] != null &&
    points[index - 1]?.[key] == null &&
    points[index + 1]?.[key] == null
  )
}

/**
 * Siapkan titik grafik. Bila jarak dua titik tidak mungkin terjadi tanpa sampel yang hilang, sisipkan titik kosong supaya garis terputus, bukan menyambung seolah ada data.
 */
export function chartPoints<T extends { at: string }>(
  series: Series<T>,
  pollIntervalSec: number,
  pick: (point: T) => { rx: number | null; tx: number | null },
): ChartPoint[] {
  const bucket = BUCKET_MS[series.bucket]
  // `at` adalah awal bucket, jadi dua sampel yang jaraknya wajar bisa tampak berjarak satu bucket lebih jauh.
  const spacing = Math.max(pollIntervalSec * 1000 * (1 + LATE), pollIntervalSec * 1000 + 10_000)
  const longest = Math.ceil(spacing / bucket) * bucket
  const points: ChartPoint[] = []
  for (const point of series.points) {
    const time = Date.parse(point.at)
    const before = points.at(-1)
    if (before && time - before.time > longest) {
      points.push({ time: (before.time + time) / 2, rx: null, tx: null })
    }
    points.push({ time, ...pick(point) })
  }
  return points
}
