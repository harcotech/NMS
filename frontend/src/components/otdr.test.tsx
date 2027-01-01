import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { afterEach, expect, test, vi } from 'vitest'

import { LinkOtdr, OtdrDialog, OtdrSwitch } from '@/components/otdr'
import { api, type LinkSide, type NetworkLink } from '@/lib/api'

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
  otdr_allowed: true,
  otdr_until: null,
  ...change,
})
const link = (a: LinkSide, b: LinkSide) => ({ id: 'l', name: 'A -> B', a, b }) as NetworkLink

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

test('yang dimatikan adalah ujung seberang tempat alatnya', async () => {
  const post = vi.spyOn(api, 'post').mockResolvedValue({ data: { success: true, message: null, until: null } })
  show(<LinkOtdr link={link(side('A'), side('B'))} />)
  expect(screen.queryByRole('button', { name: /Matikan untuk OTDR/ })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'POP A (SW-A)' }))
  fireEvent.click(screen.getByRole('button', { name: /Matikan untuk OTDR/ }))
  await screen.findByRole('dialog', { name: 'Matikan sfp-B di SW-B?' })
  expect(post).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: /Matikan 60 menit/ }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(post).toHaveBeenCalledWith('/interfaces/i-B/otdr')
})

test('ujung yang belum diizinkan tidak punya tombol', () => {
  show(<LinkOtdr link={link(side('A', { otdr_allowed: false }), side('B'))} />)
  fireEvent.click(screen.getByRole('button', { name: 'POP B (SW-B)' }))
  expect(screen.queryByRole('button', { name: /Matikan/ })).toBeNull()
  expect(screen.getByText(/belum diizinkan/)).toBeTruthy()
})

test('penolakan dari MikroTik tetap terlihat di dialognya', async () => {
  vi.spyOn(api, 'post').mockResolvedValue({
    data: { success: false, message: 'perintah OTDR belum terpasang', until: null },
  })
  show(<OtdrSwitch port={{ interface_id: 'i', name: 'sfp1', device: 'CRS' }} until={null} />)
  fireEvent.click(screen.getByRole('button', { name: /Matikan untuk OTDR/ }))
  fireEvent.click(await screen.findByRole('button', { name: /Matikan 60 menit/ }))
  expect((await screen.findByRole('alert')).textContent).toContain('belum terpasang')
})

test('port yang mati bisa dinyalakan langsung', async () => {
  const on = vi.spyOn(api, 'delete').mockResolvedValue({ data: { success: true, message: null, until: null } })
  show(<LinkOtdr link={link(side('A', { otdr_until: '2027-01-01T10:00:00Z' }), side('B'))} />)
  fireEvent.click(screen.getByRole('button', { name: /Nyalakan sekarang/ }))
  await waitFor(() => expect(on).toHaveBeenCalledWith('/interfaces/i-A/otdr'))
})

test('perintah MikroTik tampil setelah port disimpan', async () => {
  const port = { alias: null, is_sfp: true, link_name: null, oper_status: 1, allowed: false }
  vi.spyOn(api, 'get').mockImplementation(async (path) => ({
    data: path.endsWith('/commands')
      ? { content: '/snmp community add' }
      : {
          blocked: null,
          ready: false,
          minutes: 60,
          ports: [
            { ...port, interface_id: 'i1', name: 'sfp1' },
            { ...port, interface_id: 'i2', name: 'sfp2' },
          ],
        },
  }))
  const put = vi.spyOn(api, 'put').mockResolvedValue({ data: {} })
  show(<OtdrDialog device={{ id: 'd', name: 'CRS' }} onClose={() => {}} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: /sfp2/ }))
  fireEvent.click(screen.getByRole('button', { name: /Simpan, lalu lihat perintah/ }))
  expect(await screen.findByText('/snmp community add')).toBeTruthy()
  expect(put).toHaveBeenCalledWith('/devices/d/otdr', { interface_ids: ['i2'] })
})

test('izin baru dicabut setelah ditekan dua kali, lalu perintah pembersihnya tampil', async () => {
  const port = { alias: null, is_sfp: true, link_name: null, oper_status: 1, allowed: true, interface_id: 'i1', name: 'sfp1' }
  vi.spyOn(api, 'get').mockResolvedValue({ data: { blocked: null, ready: true, minutes: 60, ports: [port] } })
  const remove = vi.spyOn(api, 'delete').mockResolvedValue({ data: { content: '/snmp community remove' } })
  show(<OtdrDialog device={{ id: 'd', name: 'CRS' }} onClose={() => {}} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Cabut izin' }))
  expect(remove).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Ya, cabut izin semua port' }))
  expect(await screen.findByText('/snmp community remove')).toBeTruthy()
  expect(remove).toHaveBeenCalledWith('/devices/d/otdr')
})
