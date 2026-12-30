import { api } from '@/lib/api'
import type { TimeRange } from '@/lib/time-range'

/** Riwayat di `url` untuk rentang yang dipilih. Kunci dan rentang yang sama hanya diambil sekali. */
export function seriesQuery<S>(url: string, queryKey: readonly unknown[], range: TimeRange) {
  return {
    queryKey: [...queryKey, range.hours],
    queryFn: async () => {
      const to = Date.now()
      const params = {
        from: new Date(to - range.hours * 3_600_000).toISOString(),
        to: new Date(to).toISOString(),
        bucket: range.bucket,
      }
      return (await api.get<S>(url, { params })).data
    },
  }
}
