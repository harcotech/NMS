import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { LinkTimeline } from '@/components/link-timeline'
import { api, type LinkHistory } from '@/lib/api'
import { RANGES } from '@/lib/time-range'

afterEach(cleanup)

const show = (links: LinkHistory['links']) => {
  const data: LinkHistory = { from: '2026-12-28T00:00:00Z', to: '2026-12-29T00:00:00Z', links }
  api.defaults.adapter = async (config) => {
    expect(config.params).toEqual({ minutes: 1440 })
    await Promise.resolve()
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <LinkTimeline range={RANGES[3]!} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

it('menyebut lama gangguan tiap jalur dalam teks', async () => {
  show([
    { id: '1', name: 'A -> B', changes: [{ at: '2026-12-01T00:00:00Z', status: 'up' }] },
    {
      id: '2',
      name: 'B -> C',
      changes: [
        { at: '2026-12-01T00:00:00Z', status: 'up' },
        { at: '2026-12-28T10:00:00Z', status: 'down' },
        { at: '2026-12-28T10:05:00Z', status: 'up' },
      ],
    },
  ])
  const bands = await screen.findAllByRole('img')
  expect(bands.map((band) => band.getAttribute('aria-label'))).toEqual([
    'B -> C: Down 1 kali, 5 menit',
    'A -> B: Tidak ada gangguan',
  ])
})

it('menunjuk balok menampilkan waktu gangguan yang sebenarnya', async () => {
  show([
    {
      id: '1',
      name: 'A -> B',
      changes: [
        { at: '2026-12-01T00:00:00Z', status: 'up' },
        { at: '2026-12-28T12:00:00Z', status: 'down' },
        { at: '2026-12-28T12:00:09Z', status: 'up' },
      ],
    },
  ])
  const band = await screen.findByRole('img')
  band.getBoundingClientRect = () => new DOMRect(0, 0, 600, 32)
  // Rentangnya 24 jam dalam 96 balok: gangguan 9 detik di tengah hari ada di balok ke-49.
  fireEvent.pointerMove(band, { clientX: 305, pointerType: 'mouse' })
  expect(screen.getByText('Down, 9 detik')).toBeTruthy()
  expect(screen.getByText(/19:00:00 WIB sampai .*19:00:09 WIB/)).toBeTruthy()
  fireEvent.pointerMove(band, { clientX: 295, pointerType: 'mouse' })
  expect(screen.queryByText('Down, 9 detik')).toBeNull()
  // Keadaan yang tidak terjadi tidak perlu dijelaskan.
  expect(screen.queryByText('Satu sisi down')).toBeNull()
})

it('tidak tampil bila belum ada jalur', async () => {
  const { container } = show([])
  await waitFor(() => expect(container.innerHTML).toBe(''))
})
