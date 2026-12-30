import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { ChannelDialog } from '@/components/channel-dialog'
import { api, type Channel } from '@/lib/api'

// Dipakai kotak centang Radix, tidak ada di jsdom.
vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
)

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

const siren: Channel = {
  id: 's1',
  name: 'Sirine NOC',
  provider: 'shelly',
  session: null,
  target: '192.168.10.50',
  has_base_url: false,
  has_secret: false,
  min_severity: 'critical',
  is_fallback: false,
  enabled: true,
  from_env: false,
  healthy: true,
  health_detail: null,
  health_checked_at: null,
  siren: { output: 0, seconds: 30, triggers: ['link_down'], quiet_from: null, quiet_to: null },
}

const open = (channel: Channel) => {
  const onClose = vi.fn()
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ChannelDialog channel={channel} onClose={onClose} />
    </QueryClientProvider>,
  )
  return onClose
}

it('mengirim hanya pengaturan sirine, tanpa isian kanal pesan', async () => {
  const patch = vi.spyOn(api, 'patch').mockResolvedValue({})
  const onClose = open(siren)
  expect(screen.queryByLabelText('Token bot')).toBeNull()
  expect(screen.queryByText('Kirim alert')).toBeNull()
  fireEvent.change(screen.getByLabelText('Lama bunyi (detik)'), { target: { value: '45' } })
  fireEvent.click(screen.getByLabelText('Perangkat mati'))
  fireEvent.click(screen.getByLabelText('Jam tenang'))
  fireEvent.change(screen.getByLabelText('Selesai'), { target: { value: '05:30' } })
  fireEvent.click(screen.getByRole('button', { name: 'Simpan' }))
  await waitFor(() => expect(onClose).toHaveBeenCalled())
  expect(patch).toHaveBeenCalledWith('/notifications/channels/s1', {
    name: 'Sirine NOC',
    target: '192.168.10.50',
    enabled: true,
    siren: {
      output: 0,
      seconds: 45,
      triggers: ['link_down', 'device_down'],
      quiet_from: '22:00',
      quiet_to: '05:30',
    },
  })
})

it('tidak bisa disimpan tanpa satu pun pemicu', () => {
  open(siren)
  const save = screen.getByRole('button', { name: 'Simpan' })
  expect(save).toHaveProperty('disabled', false)
  fireEvent.click(screen.getByLabelText('Jalur antar-switch putus'))
  expect(save).toHaveProperty('disabled', true)
})
