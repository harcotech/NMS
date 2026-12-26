import type { LinkEvent, NetworkLink } from '@/lib/api'

/** Riwayat terbaru dulu. Tiap status berlaku sampai perubahan berikutnya; yang terbaru masih berlangsung. */
export function withDuration(events: LinkEvent[], now: number): (LinkEvent & { ms: number; ongoing: boolean })[] {
  return events.map((event, index) => {
    const next = events[index - 1]
    return { ...event, ms: (next ? Date.parse(next.at) : now) - Date.parse(event.at), ongoing: !next }
  })
}

const ORDER: Record<NetworkLink['status'], number> = { down: 0, degraded: 1, unknown: 2, up: 3 }

/** Warna tepi kartu jalur. */
export const EDGE: Record<NetworkLink['status'], string> = {
  up: 'border-l-[#0ca30c]',
  degraded: 'border-l-[#d99a00]',
  down: 'border-l-[#d03b3b]',
  unknown: 'border-l-slate-400',
}

/** Yang bermasalah lebih dulu; jalur nonaktif paling akhir. */
export function worstFirst(links: NetworkLink[]): NetworkLink[] {
  const rank = (link: NetworkLink) => (link.enabled ? ORDER[link.status] : 4)
  return links.toSorted((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name, 'id'))
}
