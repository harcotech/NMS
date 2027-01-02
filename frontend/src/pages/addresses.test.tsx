import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosError, AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { hosts } from '@/lib/addresses'
import { api, type IpAddress, type Session } from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { AddressesPage } from '@/pages/addresses'

const empty: Omit<IpAddress, 'address' | 'state'> = {
  record_id: null,
  device_id: null,
  device_enabled: null,
  name: null,
  kind: null,
  pop_id: null,
  pop_name: null,
  notes: null,
  mac: null,
  seen_at: null,
}
const ADDRESSES: IpAddress[] = [
  { ...empty, address: '192.0.2.1', state: 'monitored', device_id: 'd1', device_enabled: true, name: 'Router' },
  { ...empty, address: '192.0.2.10', state: 'recorded', record_id: 'r1', name: 'CCTV gudang', kind: 'CCTV' },
  { ...empty, address: '192.0.2.47', state: 'unrecorded', mac: '02:00:00:00:00:47' },
]
const NETWORKS = [
  { id: 'n1', cidr: '192.0.2.0/24', name: 'Manajemen', notes: null },
  { id: 'n2', cidr: '198.51.100.8/30', name: 'Sambungan', notes: null },
]

let calls: { method: string; url: string; body: unknown }[] = []
let refuse: Record<string, string> | undefined

beforeEach(() => {
  calls = []
  refuse = undefined
  Element.prototype.scrollIntoView = () => undefined
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    const { method = '', url = '' } = config
    if (method !== 'get') calls.push({ method, url, body: config.data && JSON.parse(config.data as string) })
    const reply = (status: number, data: unknown) => ({
      status,
      statusText: '',
      headers: new AxiosHeaders(),
      config,
      data,
    })
    if (method === 'post' && refuse) {
      const error = { code: 'validation', message: 'data tidak valid', fields: refuse }
      throw new AxiosError('', '', config, undefined, reply(422, { error }))
    }
    if (url === '/ip-networks') return reply(200, NETWORKS)
    if (url === '/ip-networks/n1/addresses') return reply(200, ADDRESSES)
    if (url.startsWith('/ip-networks/')) return reply(200, [])
    return reply(200, { items: [{ id: 'p1', name: 'POP A' }], total: 1 })
  }
})
afterEach(cleanup)

async function show(role: 'admin' | 'operator') {
  useAuth.getState().signIn({ access_token: 't', user: { role } } as Session)
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <AddressesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  return within(await screen.findByRole('group', { name: 'Peta alamat' }))
}

it('memerinci semua alamat di satu jaringan', () => {
  expect(hosts('192.0.2.0/24')).toHaveLength(256)
  expect(hosts('198.51.100.8/30')).toEqual(['198.51.100.8', '198.51.100.9', '198.51.100.10', '198.51.100.11'])
})

it('menunjukkan IP yang terpakai, kosong, dan belum dicatat', async () => {
  const map = await show('admin')
  expect(map.getAllByRole('button')).toHaveLength(256)
  expect(screen.getByText(/terpakai/).textContent).toBe('3 terpakai, 251 kosong, 1 belum dicatat')
  expect(map.getByRole('button', { name: '192.0.2.47, Tidak dikenal, Belum dicatat' })).toBeTruthy()

  await userEvent.click(map.getByRole('button', { name: '192.0.2.5, kosong' }))
  expect(screen.getByText(/belum tercatat dan tidak terlihat aktif/)).toBeTruthy()
  await userEvent.click(map.getByRole('button', { name: '192.0.2.255, tidak bisa dipakai' }))
  expect(screen.getByText(/alamat jaringan atau broadcast/)).toBeTruthy()

  await userEvent.click(screen.getByRole('button', { name: /198.51.100.8/ }))
  expect((await screen.findByText(/terpakai,/)).textContent).toBe('0 terpakai, 2 kosong')
  expect(screen.getByText('Belum ada IP yang terpakai')).toBeTruthy()
})

it('mencari menurut nama, IP, dan jenis', async () => {
  await show('operator')
  const rows = () => within(screen.getByRole('table')).getAllByRole('row').length - 1
  expect(rows()).toBe(3)
  const search = screen.getByRole('searchbox')
  await userEvent.type(search, 'cctv')
  expect(rows()).toBe(1)
  await userEvent.clear(search)
  await userEvent.type(search, '192.0.2.4')
  expect(rows()).toBe(1)
  await userEvent.type(search, 'x')
  expect(screen.getByText('Tidak ada yang cocok')).toBeTruthy()
})

it('mencatat alamat yang dipilih, dan menampilkan penolakan di kolomnya', async () => {
  const map = await show('admin')
  await userEvent.click(map.getByRole('button', { name: /192.0.2.47/ }))
  await userEvent.click(screen.getAllByRole('button', { name: 'Catat perangkat' }).at(-1)!)
  const dialog = within(screen.getByRole('dialog'))
  expect(dialog.getByLabelText<HTMLInputElement>('Alamat IP').value).toBe('192.0.2.47')
  await userEvent.type(dialog.getByLabelText('Nama'), ' Access point ')
  refuse = { address: 'sudah dicatat untuk CCTV gudang' }
  await userEvent.click(dialog.getByRole('button', { name: 'Simpan' }))
  expect(await dialog.findByText('sudah dicatat untuk CCTV gudang')).toBeTruthy()
  refuse = undefined
  await userEvent.click(dialog.getByRole('button', { name: 'Simpan' }))
  expect(calls.at(-1)).toEqual({
    method: 'post',
    url: '/ip-addresses',
    body: { address: '192.0.2.47', name: 'Access point', kind: null, pop_id: null, notes: null },
  })
})

it('perangkat yang dipantau hanya bisa diberi catatan', async () => {
  const map = await show('admin')
  await userEvent.click(map.getByRole('button', { name: /192.0.2.1,/ }))
  await userEvent.click(screen.getByRole('button', { name: 'Catatan' }))
  const dialog = within(screen.getByRole('dialog'))
  expect(dialog.queryByLabelText('Nama')).toBeNull()
  await userEvent.type(dialog.getByLabelText('Catatan'), 'Gateway')
  await userEvent.click(dialog.getByRole('button', { name: 'Simpan' }))
  expect(calls).toEqual([
    { method: 'post', url: '/ip-addresses', body: { address: '192.0.2.1', notes: 'Gateway' } },
  ])
})

it('operator hanya melihat', async () => {
  const map = await show('operator')
  for (const name of [/192.0.2.5, kosong/, /192.0.2.10,/, /192.0.2.47/]) {
    await userEvent.click(map.getByRole('button', { name }))
    expect(screen.queryByRole('button', { name: /Catat|Ubah|Hapus|Tambah/ })).toBeNull()
  }
})
