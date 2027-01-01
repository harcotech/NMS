import { useQuery } from '@tanstack/react-query'

import { fetchAll, type OpticsPort } from '@/lib/api'

/** Redaman semua port SFP di dashboard. Semua pemakainya berbagi satu permintaan. */
export function useOptics() {
  return useQuery({
    queryKey: ['optics', 'dashboard'],
    // Redaman dibaca worker tiap 5 menit.
    refetchInterval: 60_000,
    queryFn: () => fetchAll<OpticsPort>('/optics'),
  })
}
