import { AxiosError, AxiosHeaders, type InternalAxiosRequestConfig } from 'axios'
import { beforeEach, describe, expect, it } from 'vitest'

import { api, type Device, type InterfacePoint, refresh, type Session } from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { toCsv } from '@/lib/csv'
import { createPayload, initialForm, updatePayload } from '@/lib/device-form'
import { bps, uptime } from '@/lib/format'
import { affected } from '@/lib/live'
import { chartPoints, isolated } from '@/lib/series'

const session = (token: string): Session => ({
  access_token: token,
  token_type: 'Bearer',
  expires_in: 900,
  user: { id: '1', username: 'a', email: 'a@example.com', role: 'admin' },
})

/** Ganti jaringan: `answer` mengembalikan [status, isi]. */
function serve(answer: (config: InternalAxiosRequestConfig) => [number, unknown]) {
  const calls: string[] = []
  api.defaults.adapter = async (config) => {
    calls.push(config.url ?? '')
    await Promise.resolve()
    const [status, data] = answer(config)
    const response = { status, data, statusText: '', headers: new AxiosHeaders(), config }
    if (status >= 400) throw new AxiosError('gagal', undefined, config, null, response)
    return response
  }
  return calls
}

describe('sesi', () => {
  beforeEach(() => useAuth.getState().signIn(session('lama')))

  it('menukar refresh token sekali untuk banyak permintaan yang ditolak', async () => {
    const calls = serve((config) => {
      if (config.url === '/auth/refresh') return [200, session('baru')]
      return config.headers.Authorization === 'Bearer baru' ? [200, config.url] : [401, {}]
    })
    const replies = await Promise.all(['/a', '/b', '/c'].map((url) => api.get<string>(url)))
    expect(replies.map((r) => r.data)).toEqual(['/a', '/b', '/c'])
    expect(calls.filter((url) => url === '/auth/refresh')).toHaveLength(1)
  })

  it('tidak berputar bila server terus menolak', async () => {
    const calls = serve((config) =>
      config.url === '/auth/refresh' ? [200, session('baru')] : [401, {}],
    )
    await expect(api.get('/a')).rejects.toThrow()
    expect(calls).toEqual(['/a', '/auth/refresh', '/a'])
  })

  it('keluar bila refresh ditolak, tetapi tidak bila server mati', async () => {
    serve(() => [503, {}])
    await expect(refresh()).rejects.toThrow()
    expect(useAuth.getState().status).toBe('in')
    const calls = serve(() => [401, {}])
    await expect(api.get('/a')).rejects.toThrow()
    expect(calls).toEqual(['/a', '/auth/refresh'])
    expect(useAuth.getState().status).toBe('out')
  })
})

describe('form perangkat', () => {
  const device: Device = {
    id: '1',
    name: 'sw',
    hostname_or_ip: '10.0.0.1',
    vendor: 'X',
    model: null,
    snmp_port: 161,
    poll_interval_sec: 60,
    enabled: true,
    status: 'up',
    sys_descr: null,
    sys_object_id: null,
    sys_uptime_cs: null,
    sys_name: null,
    sys_location: null,
    sys_contact: null,
    last_polled_at: null,
    last_seen_at: null,
    created_at: '',
    updated_at: '',
    snmp: {
      version: 'v3',
      has_community: false,
      username: 'monitor',
      security_level: 'authNoPriv',
      auth_protocol: 'sha1',
      has_auth_password: true,
      priv_protocol: null,
      has_priv_password: false,
    },
  }

  it('hanya mengirim yang berubah', () => {
    const form = initialForm(device)
    expect(updatePayload(form, device)).toEqual({})
    expect(updatePayload({ ...form, vendor: ' ', poll_interval_sec: '30' }, device)).toEqual({
      vendor: null,
      poll_interval_sec: 30,
    })
  })

  it('menyusun kredensial sesuai tingkat keamanan', () => {
    const form = { ...initialForm(device), replaceSnmp: true, authPassword: 'rahasia-1' }
    expect(updatePayload(form, device).snmp).toEqual({
      version: 'v3',
      username: 'monitor',
      auth: { protocol: 'sha1', password: 'rahasia-1' },
    })
    const v2c = { ...initialForm(), name: 'a', hostname_or_ip: ' b ', community: 'c' }
    expect(createPayload(v2c)).toMatchObject({
      hostname_or_ip: 'b',
      snmp_port: 161,
      snmp: { version: 'v2c', community: 'c' },
    })
  })
})

it('garis grafik terputus saat sampel hilang', () => {
  const point = (minute: number, rx_bps: number): InterfacePoint => ({
    at: new Date(minute * 60_000).toISOString(),
    rx_bps,
    tx_bps: 0,
    rx_bps_max: rx_bps,
    tx_bps_max: 0,
    errors: 0,
    discards: 0,
    up_percent: 100,
  })
  const series = { from: '', to: '', bucket: '1m' as const }
  // Jarak dua menit wajar untuk polling 60 detik; sepuluh menit tidak.
  const points = [point(0, 1), point(2, 2), point(12, 3)]
  expect(chartPoints({ ...series, points }, 60).map((p) => p.rx)).toEqual([1, 2, null, 3])
  const gapped = chartPoints({ ...series, points }, 60)
  expect(gapped.map((_, i) => isolated(gapped, i, 'rx'))).toEqual([false, false, false, true])
  expect(chartPoints({ ...series, points }, 300).map((p) => p.rx)).toEqual([1, 2, 3])
})

it('format angka', () => {
  expect(bps(null)).toBe('-')
  expect(bps(0)).toBe('0 bps')
  expect(bps(1_500_000)).toBe('1,5 Mbps')
  expect(bps(999_999_999)).toBe('1.000 Mbps')
  expect(uptime(9_006_000)).toBe('1 hari 1 jam 1 menit')
})

it('event hanya memuat ulang data terkait', () => {
  expect(affected({ type: 'metrics', device_id: 'x' })).toEqual([['summary'], ['device', 'x']])
  expect(affected({ type: 'resync' })).toEqual([[]])
})

it('CSV menetralkan rumus dan mengapit koma', () => {
  expect(toCsv([['a,"b"', '=1+1', -5, null]])).toBe('"a,""b""",\'=1+1,-5,\r\n')
})
