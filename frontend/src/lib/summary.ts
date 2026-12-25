import { useQuery } from '@tanstack/react-query'

import { api, type Summary } from '@/lib/api'

/** Dipakai menu dan dashboard; kuncinya sama, jadi hanya diambil sekali. */
export function useSummary() {
  return useQuery({
    queryKey: ['summary'],
    queryFn: async () => (await api.get<Summary>('/dashboard/summary')).data,
  })
}
