import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { api } from '@/lib/api'
import { OpticsPage } from '@/pages/optics'

afterEach(cleanup)

it('port tidak aktif bisa ditampilkan walau tidak ada satu pun yang aktif', async () => {
  const asked: unknown[] = []
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    if (config.url === '/optics') asked.push((config.params as Record<string, unknown>).include_inactive)
    const data = { items: [], total: 0, hidden: 3 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <OpticsPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  expect(await screen.findByText('3 port SFP sedang tidak aktif.')).toBeTruthy()
  await userEvent.setup().click(screen.getByRole('switch', { name: 'Tampilkan port tidak aktif (3)' }))
  expect(asked).toEqual([undefined, true])
})
