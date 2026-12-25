import type { Bucket, Series } from '@/lib/api'

const BUCKET_MS: Record<Bucket, number> = {
  '1m': 60_000,
  '5m': 300_000,
  '1h': 3_600_000,
  '1d': 86_400_000,
}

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

/** Label waktu yang tersebar rata; bawaan pustaka mengikuti letak data, bukan rentangnya. */
export function timeTicks([from, to]: [number, number], count = 6): number[] {
  return Array.from({ length: count }, (_, i) => from + ((to - from) * i) / (count - 1))
}

/**
 * Siapkan titik grafik. Bila sampel hilang lebih lama dari yang wajar untuk interval polling,
 * sisipkan titik kosong supaya garis terputus, bukan menyambung seolah ada data.
 */
export function chartPoints<T extends { at: string }>(
  series: Series<T>,
  pollIntervalSec: number,
  pick: (point: T) => { rx: number | null; tx: number | null },
): ChartPoint[] {
  const longest = Math.max(BUCKET_MS[series.bucket], pollIntervalSec * 1000) * 2.5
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
