import { useState } from 'react'

import type { Bucket } from '@/lib/api'

export interface TimeRange {
  label: string
  hours: number
  bucket: Bucket
}

export const RANGES: readonly TimeRange[] = [
  { label: '15 menit', hours: 0.25, bucket: '1m' },
  { label: '1 jam', hours: 1, bucket: '1m' },
  { label: '6 jam', hours: 6, bucket: '1m' },
  { label: '24 jam', hours: 24, bucket: '5m' },
  { label: '7 hari', hours: 168, bucket: '1h' },
]

export const BUCKET_LABEL: Record<Bucket, string> = {
  '1m': '1 menit',
  '5m': '5 menit',
  '1h': '1 jam',
  '1d': '1 hari',
}

/** Rentang waktu bersama untuk semua grafik di satu halaman. */
export function useTimeRange() {
  const [range, setRange] = useState(RANGES[1]!)
  const [resets, setResets] = useState(0)
  return { range, setRange, resets, resetZoom: () => setResets((count) => count + 1) }
}
export type TimeControl = ReturnType<typeof useTimeRange>
