import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { afterEach, expect, it } from 'vitest'

import { NetwatchDialog } from '@/components/netwatch-dialog'
import { api, type NetwatchProbe } from '@/lib/api'

afterEach(cleanup)

const probe = (key: string): NetwatchProbe => ({
  key,
  kind: 'icmp',
  host: '192.0.2.1',
  status: 'up',
  ambiguous: false,
  service_id: null,
})

function open(...keys: string[]) {
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    const data = [{ id: 'r1', name: 'Router kantor', probes: keys.map(probe) }]
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NetwatchDialog onClose={() => undefined} />
    </QueryClientProvider>,
  )
}

const offered = () => screen.getAllByRole('button', { pressed: true }).map((button) => button.textContent?.trim())
const commands = () => document.querySelector('pre')?.textContent?.split('\n') ?? []

it('hanya menawarkan tujuan yang belum ada di router', async () => {
  open('Google DNS', 'Cloudflare DNS', 'Cari nama di DNS', 'Meta', 'WhatsApp')
  await screen.findByText('Tambah tujuan di Router kantor')
  // "Meta" dari contoh lama adalah Facebook, jadi tidak ditawarkan dua kali.
  expect(offered()).toEqual(['TikTok', 'YouTube', 'Instagram'])
  expect(commands()[0]).toBe(
    '/tool netwatch add name="TikTok" host=[:resolve www.tiktok.com] type=tcp-conn port=443 interval=10s',
  )
})

it('perintahnya mengikuti pilihan', async () => {
  const user = userEvent.setup()
  open()
  await user.click(await screen.findByRole('button', { name: 'TikTok' }))
  expect(commands()).toHaveLength(7)
  expect(commands().join()).not.toContain('tiktok')
  // Ping bisa tersangkut down setelah internet router putus.
  expect(commands().join()).not.toContain('icmp')
  expect(screen.getByRole('button', { name: 'Salin perintah (7 tujuan)' })).toBeTruthy()
})
