import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { afterEach, expect, test, vi } from 'vitest'

import { LinkPorts, PortControlDialog, PortSwitch } from '@/components/port-control'
import { api, type LinkSide, type NetworkLink, type PortControlSettings } from '@/lib/api'

const show = (children: ReactNode) =>
  render(<QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>)

const side = (name: string, change: Partial<LinkSide> = {}): LinkSide => ({
  pop_id: name,
  pop_name: `POP ${name}`,
  device_id: `d-${name}`,
  device_name: `SW-${name}`,
  interface_id: `i-${name}`,
  if_index: 1,
  if_name: `sfp-${name}`,
  if_alias: null,
  oper_status: 1,
  controllable: true,
  off_until: null,
  ...change,
})
const link = (a: LinkSide, b: LinkSide) => ({ id: 'l', name: 'A -> B', a, b }) as NetworkLink

const settings = (change: Partial<PortControlSettings> = {}): PortControlSettings => ({
  blocked: null,
  site_commands: '/ip firewall filter add',
  user_commands: '/user add name=nms',
  login: null,
  minutes: 60,
  ports: ['sfp1', 'sfp2'].map((name) => ({
    interface_id: `i-${name}`,
    name,
    alias: null,
    is_sfp: true,
    link_name: null,
    oper_status: 1,
    controllable: false,
  })),
  ...change,
})
const login = { username: 'nms', verified: true, tested_at: '2027-01-02T10:00:00Z', test_error: null }

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

test('Disable baru dikirim setelah dikonfirmasi', async () => {
  const post = vi.spyOn(api, 'post').mockResolvedValue({ data: { success: true, message: null, off_until: null } })
  show(<LinkPorts link={link(side('A', { controllable: false }), side('B'))} />)
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  await screen.findByRole('dialog', { name: 'Matikan sfp-B di SW-B?' })
  expect(post).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(post).toHaveBeenCalledExactlyOnceWith('/interfaces/i-B/disable')
})

test('port yang mati hanya punya tombol Enable, juga bila izinnya sudah dicabut', async () => {
  const post = vi.spyOn(api, 'post').mockResolvedValue({ data: { success: true, message: null, off_until: null } })
  show(
    <LinkPorts
      link={link(side('A', { controllable: false, off_until: '2027-01-02T10:00:00Z' }), side('B', { controllable: false }))}
    />,
  )
  expect(screen.queryByRole('button', { name: 'Disable' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Enable' }))
  await waitFor(() => expect(post).toHaveBeenCalledWith('/interfaces/i-A/enable'))
})

test('penolakan dari perangkat tetap terlihat di dialognya', async () => {
  vi.spyOn(api, 'post').mockResolvedValue({ data: { success: false, message: 'login SSH ditolak', off_until: null } })
  show(<PortSwitch port={{ interface_id: 'i', name: 'sfp1', device: 'CRS' }} offUntil={null} />)
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  await screen.findByRole('dialog')
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  expect((await screen.findByRole('alert')).textContent).toContain('login SSH ditolak')
})

test('port baru bisa dipilih setelah login berhasil', async () => {
  let stored = settings()
  vi.spyOn(api, 'get').mockImplementation(async () => ({ data: stored }))
  const put = vi.spyOn(api, 'put').mockImplementation(async (path) => {
    const ports = stored.ports.map((port, at) => ({ ...port, controllable: at === 1 }))
    stored = path.endsWith('/login') ? settings({ login }) : { ...stored, ports }
    return { data: stored }
  })
  show(<PortControlDialog device={{ id: 'd', name: 'CRS' }} onClose={() => {}} />)
  expect(await screen.findByText('/ip firewall filter add')).toBeTruthy()
  expect(screen.queryByRole('checkbox')).toBeNull()
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'uji' } })
  fireEvent.click(screen.getByRole('button', { name: 'Simpan dan uji' }))
  fireEvent.click(await screen.findByRole('checkbox', { name: /sfp2/ }))
  expect(put).toHaveBeenCalledWith('/devices/d/port-control/login', { username: 'nms', password: 'uji' })
  // Password tidak tertinggal di layar.
  expect(screen.queryByLabelText('Password')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Simpan port' }))
  expect(await screen.findByRole('button', { name: 'Port tersimpan' })).toBeTruthy()
  expect(put).toHaveBeenLastCalledWith('/devices/d/port-control/ports', { interface_ids: ['i-sfp2'] })
})

test('login yang gagal menampilkan sebabnya', async () => {
  const failed = { ...login, verified: false, test_error: 'perangkat tidak menjawab SSH' }
  vi.spyOn(api, 'get').mockResolvedValue({ data: settings({ login: failed }) })
  show(<PortControlDialog device={{ id: 'd', name: 'CRS' }} onClose={() => {}} />)
  expect(await screen.findByText(/Gagal masuk: perangkat tidak menjawab SSH/)).toBeTruthy()
  expect(screen.queryByRole('checkbox')).toBeNull()
})

test('login baru dihapus setelah ditekan dua kali', async () => {
  vi.spyOn(api, 'get').mockResolvedValue({ data: settings({ login }) })
  const remove = vi.spyOn(api, 'delete').mockResolvedValue({ data: undefined })
  show(<PortControlDialog device={{ id: 'd', name: 'CRS' }} onClose={() => {}} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Hapus login' }))
  expect(remove).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Ya, hapus login dan pilihan port' }))
  await waitFor(() => expect(remove).toHaveBeenCalledWith('/devices/d/port-control'))
})
