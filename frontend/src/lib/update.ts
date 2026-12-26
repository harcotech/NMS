import { useQuery } from '@tanstack/react-query'

import { api, type UpdateStatus } from '@/lib/api'

export const UPDATE_KEY = ['system-update']

export const isBusy = (data: UpdateStatus | undefined) =>
  Boolean(data && (data.requested_at || data.run?.state === 'running'))

/** Dipakai menu dan halaman Pembaruan. API sempat mati saat pembaruan, jadi terus dicoba. */
export function useUpdate(enabled: boolean) {
  return useQuery({
    queryKey: UPDATE_KEY,
    enabled,
    refetchInterval: (query) => (isBusy(query.state.data) ? 3000 : 60_000),
    queryFn: async () => (await api.get<UpdateStatus>('/system/update')).data,
  })
}
