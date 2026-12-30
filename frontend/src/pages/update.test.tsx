import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { api, type UpdateStatus } from '@/lib/api'
import { RELEASES } from '@/lib/releases'
import { UpdatePage } from '@/pages/update'

import deployed from '../../../deploy/version?raw'

const base: UpdateStatus = {
  available: true,
  current: 'aaaaaaa111',
  current_version: null,
  latest: 'bbbbbbb222',
  latest_version: 'v1.0.0',
  building: null,
  commits: [{ id: 'bbbbbbb222', version: 'v1.0.0', at: '2026-12-26T00:00:00Z', subject: 'Perbaiki grafik' }],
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

it('menampilkan nomor versi, atau kode commit bila belum bernomor', async () => {
  const { container } = open()
  await screen.findByText('Versi baru tersedia')
  expect(container.textContent).toContain('Terpasang aaaaaaa, terbaru v1.0.0.')
  await userEvent.click(screen.getByRole('button', { name: 'Perbarui sekarang' }))
  expect(screen.getByText('Perbarui ke v1.0.0?')).toBeTruthy()
})

it('tidak menawarkan versi yang masih dirakit di GitHub', async () => {
  status = { ...base, latest: base.current, latest_version: 'v1.0.0', commits: [], building: 'v1.0.1' }
  const { container } = open()
  await screen.findByText('Versi baru sedang disiapkan')
  expect(container.textContent).toContain('v1.0.1 masih dirakit di GitHub')
  expect(screen.queryByRole('button', { name: /Perbarui|Pasang/ })).toBeNull()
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

it('menampilkan fitur tiap versi, dengan versi terbaru terbuka', async () => {
  open()
  await screen.findByText('Versi baru tersedia')
  const items = screen.getAllByRole<HTMLDetailsElement>('group')
  expect(items.map((item) => item.open)).toEqual(RELEASES.map((_, index) => index === 0))
  expect(items.map((item) => item.querySelectorAll('li').length)).toEqual(RELEASES.map((r) => r.features.length))
})

it('mencatat versi di deploy/version sebagai yang teratas', () => {
  expect(RELEASES[0]?.version.startsWith(`v${deployed.trim()}.`)).toBe(true)
})
