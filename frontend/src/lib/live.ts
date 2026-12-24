import { QueryClient, type QueryKey } from '@tanstack/react-query'
import { useEffect } from 'react'
import { create } from 'zustand'

import { api } from '@/lib/api'

export type LiveStatus = 'connecting' | 'open' | 'closed'

export const useLive = create<{ status: LiveStatus }>()(() => ({ status: 'connecting' }))

type LiveEvent =
  | { type: 'metrics' | 'alerts' | 'device_status'; device_id: string }
  | { type: 'resync' }

/** Data yang perlu diambil ulang. Kunci kosong cocok dengan semua query. */
export function affected(event: LiveEvent): QueryKey[] {
  switch (event.type) {
    case 'metrics':
      return [['summary'], ['device', event.device_id]]
    case 'device_status':
      return [['summary'], ['devices'], ['device', event.device_id]]
    case 'alerts':
      return [['summary'], ['alerts']]
    case 'resync':
      return [[]]
  }
}

/** Banyak perangkat bisa melapor bersamaan, jadi pengambilan ulang digabung. */
const FLUSH_MS = 2000
const MAX_BACKOFF_MS = 30_000

export function useLiveUpdates(client: QueryClient) {
  useEffect(() => {
    let socket: WebSocket | undefined
    let retry: ReturnType<typeof setTimeout> | undefined
    let stopped = false
    let attempt = 0
    const pending = new Map<string, QueryKey>()

    const flush = setInterval(() => {
      const keys = [...pending.values()]
      pending.clear()
      for (const queryKey of keys) void client.invalidateQueries({ queryKey })
    }, FLUSH_MS)

    const reconnect = () => {
      if (stopped) return
      useLive.setState({ status: 'closed' })
      const delay = Math.min(1000 * 2 ** attempt++, MAX_BACKOFF_MS)
      retry = setTimeout(() => void connect(), delay * (0.5 + Math.random() / 2))
    }

    const connect = async () => {
      let ticket: string
      try {
        ticket = (await api.post<{ ticket: string }>('/auth/ws-ticket')).data.ticket
      } catch {
        reconnect()
        return
      }
      if (stopped) return
      const url = new URL('/api/v1/ws', window.location.href)
      url.protocol = url.protocol.replace('http', 'ws')
      socket = new WebSocket(url, ['nms', `ticket.${ticket}`])
      socket.onopen = () => {
        attempt = 0
        useLive.setState({ status: 'open' })
        // Event selama terputus sudah hilang.
        pending.set('[]', [])
      }
      socket.onmessage = (message: MessageEvent<string>) => {
        for (const key of affected(JSON.parse(message.data) as LiveEvent)) {
          pending.set(JSON.stringify(key), key)
        }
      }
      socket.onclose = reconnect
    }

    useLive.setState({ status: 'connecting' })
    void connect()
    return () => {
      stopped = true
      clearInterval(flush)
      clearTimeout(retry)
      if (socket) {
        socket.onclose = null
        socket.close()
      }
    }
  }, [client])
}

export function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 5000,
        retry: 1,
        // Tanpa koneksi langsung, data tetap diperbarui berkala.
        refetchInterval: () => (useLive.getState().status === 'open' ? false : 30_000),
      },
    },
  })
}
