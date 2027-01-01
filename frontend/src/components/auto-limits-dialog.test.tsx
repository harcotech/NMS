import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { AxiosHeaders, type InternalAxiosRequestConfig } from 'axios'
import { afterEach, expect, it, vi } from 'vitest'

import { AutoLimitsDialog } from '@/components/auto-limits-dialog'
import { api, type OpticsNormal } from '@/lib/api'

afterEach(cleanup)

const port = (name: string, normal: number, rest: Partial<OpticsNormal> = {}): OpticsNormal => ({
  interface_id: name,
  port: name,
  if_alias: null,
  device_name: 'CRS',
  rx_power_dbm: normal,
  has_limits: false,
  readings: 2016,
  normal_dbm: normal,
  suggestion: { rx_warn_low_dbm: normal - 3, rx_crit_low_dbm: normal - 6 },
  unsuggested: null,
  ...rest,
})

function show(ports: OpticsNormal[], fail?: string) {
  const saved: [string, unknown][] = []
  api.defaults.adapter = async (config: InternalAxiosRequestConfig) => {
    const reply = { status: 200, statusText: 'OK', headers: new AxiosHeaders(), config }
    if (config.method !== 'patch') return { ...reply, data: ports }
    if (fail && config.url?.includes(fail)) throw new Error('terputus')
    saved.push([config.url ?? '', JSON.parse(String(config.data))])
    return { ...reply, data: {} }
  }
  const onClose = vi.fn()
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AutoLimitsDialog onClose={onClose} />
    </QueryClientProvider>,
  )
  return { saved, onClose }
}

it('mengisi port yang belum punya batas, kecuali yang dikeluarkan atau tidak bisa diusulkan', async () => {
  const { saved, onClose } = show([
    port('sfp1', -6),
    port('sfp2', -7, { rx_power_dbm: -10 }),
    port('sfp3', -12, { suggestion: null, unsuggested: 'near_minimum' }),
    port('sfp4', -5, { suggestion: null, unsuggested: 'few_readings', readings: 3 }),
    port('sfp5', -5, { has_limits: true }),
  ])
  const boxes = await screen.findAllByRole<HTMLInputElement>('checkbox')
  expect(boxes.map((box) => [box.checked, box.disabled])).toEqual([
    [true, false],
    [true, false],
    [false, true],
    [false, true],
  ])
  expect(screen.getByText(/Isi manual dari datasheet/)).toBeTruthy()
  expect(screen.getByText(/Baru 3 pembacaan/)).toBeTruthy()
  expect(screen.getAllByText(/alert dibuat pada pembacaan berikutnya/)).toHaveLength(1)
  expect(screen.getByText(/1 port lain sudah punya batas/)).toBeTruthy()

  fireEvent.click(boxes[1]!)
  fireEvent.click(screen.getByRole('button', { name: 'Isi 1 port' }))
  await waitFor(() => expect(onClose).toHaveBeenCalled())
  expect(saved).toEqual([['/interfaces/sfp1/optics', { rx_warn_low_dbm: -9, rx_crit_low_dbm: -12 }]])
})

it('tetap terbuka dan menampilkan galat bila sebagian gagal disimpan', async () => {
  const { saved, onClose } = show([port('sfp1', -6), port('sfp2', -7)], 'sfp2')
  fireEvent.click(await screen.findByRole('button', { name: 'Isi 2 port' }))
  await screen.findByRole('alert')
  expect(saved).toHaveLength(1)
  expect(onClose).not.toHaveBeenCalled()
})

it('tidak bisa disimpan bila semua port sudah punya batas', async () => {
  show([port('sfp1', -6, { has_limits: true })])
  await screen.findByText(/Semua port sudah punya batas/)
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Isi' }).disabled).toBe(true)
})
