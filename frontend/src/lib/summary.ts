import { useQuery } from '@tanstack/react-query'

import { api, type Summary } from '@/lib/api'
import { setTimeZone } from '@/lib/format'

/** Dipakai menu dan dashboard; kuncinya sama, jadi hanya diambil sekali. */
export function useSummary() {
  return useQuery({
    queryKey: ['summary'],
    // Worker yang mati tidak mengirim event, jadi keadaannya hanya terlihat dengan mengambil ulang.
    refetchInterval: 30_000,
    queryFn: async () => {
      const { data } = await api.get<Summary>('/dashboard/summary')
      setTimeZone(data.timezone)
      return data
    },
  })
}
