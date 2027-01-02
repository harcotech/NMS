import { useQuery } from '@tanstack/react-query'

import { fetchAll, type OpticsPort } from '@/lib/api'
import { number } from '@/lib/format'

/** Keterangan port yang disembunyikan, atau `null` bila semuanya aktif. */
export function inactiveNote(ports: OpticsPort[]): string | null {
  const count = ports.filter((port) => !port.is_active).length
  if (count === 0) return null
  return count === ports.length
    ? `Semua ${number(count)} port SFP sedang tidak aktif`
    : `${number(count)} port tidak aktif disembunyikan`
}

/** Redaman semua port SFP, termasuk yang tidak aktif. Semua pemakainya berbagi satu permintaan. */
export function useOptics() {
  return useQuery({
    queryKey: ['optics', 'all'],
    // Polling tidak mengirim event untuk redaman, dan nilainya hanya berubah tiap 5 menit.
    refetchInterval: 60_000,
    queryFn: () => fetchAll<OpticsPort>('/optics', { include_inactive: true }),
  })
}
