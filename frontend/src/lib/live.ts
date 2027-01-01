import { QueryClient, type QueryKey } from '@tanstack/react-query'
import { useEffect } from 'react'
import { create } from 'zustand'

import { api, type DeviceStatus, type NetworkLink } from '@/lib/api'

export type LiveStatus = 'connecting' | 'open' | 'closed'
export const LIVE: Record<LiveStatus, string> = {
  connecting: 'Menyambung...',
  open: 'Langsung',
  closed: 'Terputus',
}

export const useLive = create<{ status: LiveStatus }>()(() => ({ status: 'connecting' }))

export type LiveEvent =
  | { type: 'metrics' | 'alerts'; device_id: string }
  | { type: 'device_status'; device_id: string; status: DeviceStatus }
  | {
      type: 'link_event'
      device_id: string
      interface_id: string | null
      state: 'up' | 'down'
      source: 'trap' | 'syslog'
      at: string
    }
  | { type: 'link_status'; link_id: string; status: NetworkLink['status'] }
  | { type: 'ports'; device_id: string }
  | { type: 'logs' }
  | { type: 'notifications' }
  | { type: 'vpn' }
  | { type: 'traffic' }
  | { type: 'system' }
  | { type: 'service' | 'service_alerts'; service_id: string }
  | { type: 'resync' }
  // Jawaban atas `subscribe`.
  | { type: 'subscribed' }

type TickerEvent = Extract<LiveEvent, { type: 'link_event' | 'link_status' | 'device_status' }>

const TICKER_MAX = 20

/** Kejadian yang diterima sejak aplikasi dibuka, terbaru dulu. */
export const useTicker = create<{ items: { key: number; at: number; event: TickerEvent }[] }>()(() => ({
  items: [],
}))

let tickerKey = 0
function tick(event: LiveEvent) {
  if (event.type !== 'link_event' && event.type !== 'link_status' && event.type !== 'device_status') return
  const item = { key: tickerKey++, at: Date.now(), event }
  useTicker.setState(({ items }) => ({ items: [item, ...items].slice(0, TICKER_MAX) }))
}

let socket: WebSocket | undefined
/** Banyaknya tampilan yang sedang mengikuti log. */
let logViewers = 0

function subscribe() {
  if (socket?.readyState !== WebSocket.OPEN) return
  const topics = ['dashboard', 'links', 'alerts', ...(logViewers > 0 ? ['logs'] : [])]
  socket.send(JSON.stringify({ type: 'subscribe', topics }))
}

/** Pemberitahuan log hanya diminta selama ada yang melihatnya. */
export function useLogTopic(active: boolean) {
  useEffect(() => {
    if (!active) return
    logViewers += 1
    subscribe()
    return () => {
      logViewers -= 1
      subscribe()
    }
  }, [active])
}

/** Pesan yang rusak dianggap event terlewat, jadi semua data diambil ulang. */
export function parseEvent(data: string): LiveEvent {
  try {
    const event: unknown = JSON.parse(data)
    if (typeof event === 'object' && event !== null && 'type' in event) return event as LiveEvent
  } catch {
    // Ditangani di bawah.
  }
  console.warn('Pesan WebSocket tidak bisa dibaca')
  return { type: 'resync' }
}

/** Data yang perlu diambil ulang. Kunci kosong cocok dengan semua query. */
export function affected(event: LiveEvent): QueryKey[] {
  switch (event.type) {
    case 'metrics':
      return [['summary'], ['device', event.device_id]]
    case 'traffic':
      return [['traffic']]
    case 'device_status':
      return [['summary'], ['devices'], ['device', event.device_id]]
    case 'alerts':
    case 'system':
      return [['summary'], ['alerts']]
    case 'service':
      return [['summary'], ['services']]
    case 'service_alerts':
      return [['summary'], ['services'], ['service-board'], ['alerts']]
    case 'link_status':
      return [['summary'], ['links']]
    case 'ports':
      return [['links'], ['device', event.device_id]]
    case 'notifications':
      return [['summary'], ['notifications']]
    case 'vpn':
      return [['summary'], ['vpn']]
    case 'logs':
      return [['logs']]
    case 'resync':
      return [[]]
    // Laporan perangkat, belum diverifikasi: data port baru berubah setelah polling.
    case 'link_event':
      return []
    // Server yang lebih baru bisa mengirim jenis yang belum dikenal halaman lama.
    default:
      return []
  }
}

/** Banyak perangkat bisa melapor bersamaan, jadi pengambilan ulang digabung. */
const FLUSH_MS = 2000
/** Gangguan ditampilkan secepatnya, tetapi tetap paling sering sekali per detik. */
const URGENT_MS = 100
const URGENT_GAP_MS = 1000
const URGENT = new Set<LiveEvent['type']>(['link_status', 'device_status', 'alerts', 'service_alerts', 'system'])
const MAX_BACKOFF_MS = 30_000

export function useLiveUpdates(client: QueryClient) {
  useEffect(() => {
    let retry: ReturnType<typeof setTimeout> | undefined
    let stopped = false
    let attempt = 0
    const pending = new Map<string, QueryKey>()

    let urgent: ReturnType<typeof setTimeout> | undefined
    let flushed = 0
    const flush = () => {
      urgent = undefined
      if (pending.size === 0) return
      flushed = Date.now()
      const keys = [...pending.values()]
      pending.clear()
      for (const queryKey of keys) void client.invalidateQueries({ queryKey })
    }
    const regular = setInterval(flush, FLUSH_MS)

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
        if (logViewers > 0) subscribe()
      }
      socket.onmessage = (message: MessageEvent<string>) => {
        const event = parseEvent(message.data)
        tick(event)
        if (URGENT.has(event.type)) {
          urgent ??= setTimeout(flush, Math.max(URGENT_MS, flushed + URGENT_GAP_MS - Date.now()))
        }
        for (const key of affected(event)) {
          pending.set(JSON.stringify(key), key)
        }
      }
      socket.onclose = reconnect
    }

    useLive.setState({ status: 'connecting' })
    void connect()
    return () => {
      stopped = true
      clearInterval(regular)
      clearTimeout(urgent)
      clearTimeout(retry)
      if (socket) {
        socket.onclose = null
        socket.close()
        socket = undefined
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
