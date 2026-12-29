import type { NetworkLink, StatusChange } from '@/lib/api'
import { duration } from '@/lib/format'

type Status = NetworkLink['status']

export interface Span {
  status: Status
  /** Awal sebenarnya, bisa sebelum rentang yang ditampilkan. */
  since: number
  from: number
  to: number
}

/** Ubah perubahan status menjadi rentang yang menutup seluruh `from` sampai `to`. */
export function spans(changes: StatusChange[], from: number, to: number): Span[] {
  const all: Span[] = []
  const first = changes[0] ? Date.parse(changes[0].at) : to
  if (first > from) all.push({ status: 'unknown', since: from, from, to: Math.min(first, to) })
  changes.forEach(({ at, status }, index) => {
    const since = Date.parse(at)
    const next = changes[index + 1]
    const end = next ? Math.min(Date.parse(next.at), to) : to
    const last = all.at(-1)
    if (last?.status === status) last.to = Math.max(last.to, end)
    else all.push({ status, since, from: Math.max(since, from), to: end })
  })
  return all.filter((span) => span.to > span.from)
}

const total = (list: Span[], status: Status) =>
  list.reduce((sum, span) => (span.status === status ? sum + span.to - span.from : sum), 0)

/** Lama tiap gangguan di dalam rentang. */
export function trouble(list: Span[]): string {
  const down = list.filter((span) => span.status === 'down').length
  const parts = [
    down > 0 && `Down ${down} kali, ${duration(total(list, 'down'))}`,
    total(list, 'degraded') > 0 && `satu sisi down ${duration(total(list, 'degraded'))}`,
    total(list, 'unknown') > 0 && `belum diketahui ${duration(total(list, 'unknown'))}`,
  ].filter((part) => part !== false)
  if (parts.length === 0) return 'Tidak ada gangguan'
  const text = parts.join(', ')
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** Yang paling lama terganggu lebih dulu; sisanya tetap menurut nama. */
export function mostTroubled<T extends { list: Span[] }>(rows: T[]): T[] {
  return rows.toSorted(
    (a, b) =>
      total(b.list, 'down') - total(a.list, 'down') ||
      total(b.list, 'degraded') - total(a.list, 'degraded'),
  )
}

/** Rentang di titik `at`. Gangguan singkat hampir tidak punya lebar, jadi yang berjarak `slack` pun kena. */
export function spanAt(list: Span[], at: number, slack: number): Span | undefined {
  const inside = list.find((span) => at >= span.from && at <= span.to)
  if (inside && inside.status !== 'up') return inside
  return (
    list.find((span) => span.status !== 'up' && at >= span.from - slack && at <= span.to + slack) ?? inside
  )
}
