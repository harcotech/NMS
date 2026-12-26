import { monthStart } from '@/lib/format'

export const PERIODS = [
  { value: 'day', label: '24 jam terakhir' },
  { value: 'week', label: '7 hari terakhir' },
  { value: 'month', label: 'Bulan ini' },
  { value: 'last-month', label: 'Bulan lalu' },
] as const
export type Period = (typeof PERIODS)[number]['value']

const DAY_MS = 86_400_000

/** Batas bulan mengikuti zona waktu server, supaya angkanya sama dari perangkat mana pun dibuka. */
export function range(period: Period, now: Date): { from: Date; to: Date } {
  switch (period) {
    case 'day':
      return { from: new Date(now.getTime() - DAY_MS), to: now }
    case 'week':
      return { from: new Date(now.getTime() - 7 * DAY_MS), to: now }
    case 'month':
      return { from: monthStart(now), to: now }
    case 'last-month':
      return { from: monthStart(now, 1), to: monthStart(now) }
  }
}
