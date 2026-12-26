import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { api, type UpdateStatus } from '@/lib/api'
import { UpdatePage } from '@/pages/update'

const base: UpdateStatus = {
  available: true,
  current: 'aaaaaaa111',
  latest: 'bbbbbbb222',
  commits: [{ id: 'bbbbbbb222', at: '2026-12-26T00:00:00Z', subject: 'Perbaiki grafik' }],
  checked_at: '2026-12-26T00:00:00Z',
  check_error: null,
  requested_at: null,
  run: null,
}
let status: UpdateStatus
let posts: (string | undefined)[]

beforeEach(() => {
  status = base
  posts = []
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    if (config.method === 'post') {
      posts.push(config.url)
      status = { ...status, requested_at: new Date().toISOString() }
    }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data: status }
  }
})
afterEach(cleanup)

const open = () =>
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <UpdatePage />
    </QueryClientProvider>,
  )

it('meminta pembaruan hanya setelah dikonfirmasi', async () => {
  open()
  expect(await screen.findByText('Perbaiki grafik')).toBeTruthy()
  await userEvent.click(screen.getByRole('button', { name: 'Perbarui sekarang' }))
  expect(posts).toEqual([])
  await userEvent.click(screen.getByRole('button', { name: 'Perbarui' }))
  expect(await screen.findByText('Menunggu server memulai pembaruan')).toBeTruthy()
  expect(posts).toEqual(['/system/update'])
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Perbarui sekarang' }).disabled).toBe(true)
})

it('menampilkan sebab kegagalan dan tetap bisa dicoba lagi', async () => {
  status = {
    ...base,
    run: {
      state: 'failed',
      started_at: '2026-12-26T00:00:00Z',
      finished_at: '2026-12-26T00:10:00Z',
      step: 'Membangun',
      error: 'build gagal.',
      log: ['GAGAL: build gagal.'],
    },
  }
  open()
  expect((await screen.findByRole('alert')).textContent).toContain('build gagal.')
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Perbarui sekarang' }).disabled).toBe(false)
})

it('memberi petunjuk bila server belum mendukung', async () => {
  status = { ...base, available: false, current: null, latest: null, commits: [] }
  open()
  expect(await screen.findByText('Pembaruan dari web belum aktif')).toBeTruthy()
  expect(screen.queryByRole('button')).toBeNull()
})
