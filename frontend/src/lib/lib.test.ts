import { AxiosError, AxiosHeaders, type InternalAxiosRequestConfig } from 'axios'
import { beforeEach, describe, expect, it } from 'vitest'

import { api, type Device, type InterfacePoint, refresh, type Session, type LinkEvent, type NetworkLink } from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { toCsv } from '@/lib/csv'
import { createPayload, initialForm, updatePayload } from '@/lib/device-form'
import { bps, dateTime, dbm, duration, setTimeZone, sortable, stamp, uptime } from '@/lib/format'
import { withDuration, worstFirst } from '@/lib/links'
import { affected, parseEvent } from '@/lib/live'
import { range } from '@/lib/period'
import { chartPoints, isolated, nearest, stats } from '@/lib/series'
import { bounds, seriesOption } from '@/lib/series-option'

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
    pop_id: null,
    pop_name: null,
    maintenance_until: null,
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
    health: {} as Device['health'],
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
  const bpsOf = (p: InterfacePoint) => ({ rx: p.rx_bps, tx: p.tx_bps })
  const series = { from: '', to: '', bucket: '1m' as const }
  // Jarak dua menit wajar untuk polling 60 detik; sepuluh menit tidak.
  const points = [point(0, 1), point(2, 2), point(12, 3)]
  expect(chartPoints({ ...series, points }, 60, bpsOf).map((p) => p.rx)).toEqual([1, 2, null, 3])
  const gapped = chartPoints({ ...series, points }, 60, bpsOf)
  expect(gapped.map((_, i) => isolated(gapped, i, 'rx'))).toEqual([false, false, false, true])
  expect(chartPoints({ ...series, points }, 300, bpsOf).map((p) => p.rx)).toEqual([1, 2, null, 3])
  const five = [point(0, 1), point(5, 2), point(15, 3)]
  expect(chartPoints({ ...series, points: five }, 300, bpsOf).map((p) => p.rx)).toEqual([1, 2, null, 3])
  // Bucket lima menit yang kosong berarti lima polling hilang.
  const wide = { ...series, bucket: '5m' as const, points: five }
  expect(chartPoints(wide, 60, bpsOf).map((p) => p.rx)).toEqual([1, 2, null, 3])
})

describe('polling 60 detik dalam bucket satu menit', () => {
  /** Seperti API: sampel (detik) dikelompokkan ke awal menitnya. */
  const gaps = (seconds: number[]) => {
    const minutes = [...new Set(seconds.map((s) => Math.floor(s / 60)))]
    const points = minutes.map((m) => ({ at: new Date(m * 60_000).toISOString() }))
    const series = { from: '', to: '', bucket: '1m' as const, points }
    return chartPoints(series, 60, () => ({ rx: 1, tx: 1 })).filter((p) => p.rx === null).length
  }
  const jitter = [0, 5, -5, 3, -4, 5, 0, -5, 5, -1]
  const samples = (phase: number) => Array.from({ length: 200 }, (_, i) => 600 + i * 60 + phase + (jitter[i % 10] ?? 0))

  it('jitter 5 detik tidak pernah memutus garis', () => {
    for (let phase = 0; phase < 60; phase++) expect(gaps(samples(phase))).toBe(0)
  })

  it('sampel yang hilang memutus garis', () => {
    for (let phase = 0; phase < 60; phase++) {
      expect(gaps(samples(phase).filter((_, i) => i < 50 || i > 52))).toBe(1)
    }
  })
})

describe('periode laporan memakai zona server', () => {
  const bounds = (zone: string, period: 'month' | 'last-month', now: string) => {
    setTimeZone(zone)
    const { from, to } = range(period, new Date(now))
    setTimeZone('Asia/Jakarta')
    return [from.toISOString(), to.toISOString()]
  }

  it('bulan berganti menurut WIB, bukan UTC atau jam browser', () => {
    // 31 Des 18.30 UTC sudah 1 Jan 01.30 WIB.
    expect(bounds('Asia/Jakarta', 'month', '2026-12-31T18:30:00Z')).toEqual([
      '2026-12-31T17:00:00.000Z',
      '2026-12-31T18:30:00.000Z',
    ])
    expect(bounds('Asia/Jakarta', 'last-month', '2026-12-31T18:30:00Z')).toEqual([
      '2026-11-30T17:00:00.000Z',
      '2026-12-31T17:00:00.000Z',
    ])
    expect(bounds('Asia/Jakarta', 'last-month', '2026-12-31T16:59:59Z')).toEqual([
      '2026-10-31T17:00:00.000Z',
      '2026-11-30T17:00:00.000Z',
    ])
  })

  it('tetap tengah malam saat selisih UTC berubah di dalam bulan', () => {
    expect(bounds('America/New_York', 'last-month', '2026-04-10T12:00:00Z')).toEqual([
      '2026-03-01T05:00:00.000Z',
      '2026-04-01T04:00:00.000Z',
    ])
  })

  it('jam di CSV sama dengan jam server', () => {
    expect(sortable('2026-12-24T17:05:00Z')).toBe('2026-12-25 00:05')
  })
})

it('format angka', () => {
  expect(bps(null)).toBe('-')
  expect(bps(0)).toBe('0 bps')
  expect(bps(1_500_000)).toBe('1,5 Mbps')
  expect(bps(999_999_999)).toBe('1.000 Mbps')
  expect(stamp('2026-12-25T03:15:42Z')).toBe('25 Des 10:15:42 WIB')
  expect(dateTime('2026-12-24T17:05:00Z')).toBe('25 Des 2026 00:05')
  setTimeZone('Asia/Jayapura')
  expect(stamp('2026-12-25T03:15:42Z')).toBe('25 Des 12:15:42 WIT')
  setTimeZone('Asia/Jakarta')
  expect([0, 61_000, 7_200_000, 90_061_000].map(duration)).toEqual([
    '0 detik',
    '1 menit 1 detik',
    '2 jam',
    '1 hari 1 jam',
  ])
  expect(dbm(-21.54)).toBe('-21,5 dBm')
  expect(uptime(9_006_000)).toBe('1 hari 1 jam 1 menit')
})

it('event hanya memuat ulang data terkait', () => {
  expect(affected({ type: 'metrics', device_id: 'x' })).toEqual([['summary'], ['device', 'x']])
  expect(affected({ type: 'resync' })).toEqual([[]])
  expect(affected({ type: 'link_status', link_id: 'x', status: 'down' })).toEqual([['summary'], ['links']])
  expect(affected({ type: 'notifications' })).toEqual([['summary'], ['notifications']])
  expect(affected({ type: 'logs' })).toEqual([['logs']])
  expect(affected({ type: 'traffic' })).toEqual([['traffic']])
  expect(affected({ type: 'system' })).toEqual([['summary'], ['alerts']])
  expect(affected(JSON.parse('{"type":"jenis_baru"}'))).toEqual([])
})

it('CSV menetralkan rumus dan mengapit koma', () => {
  expect(toCsv([['a,"b"', '=1+1', -5, null]])).toBe('"a,""b""",\'=1+1,-5,\r\n')
})

it('pesan WebSocket yang rusak tidak menghentikan pembaruan', () => {
  expect(parseEvent('{"type":"logs"}')).toEqual({ type: 'logs' })
  for (const bad of ['', 'bukan json', 'null', '[]']) {
    expect(parseEvent(bad)).toEqual({ type: 'resync' })
  }
})

it('riwayat jalur menghitung lama tiap status', () => {
  const event = (id: number, second: number): LinkEvent => ({
    id,
    at: new Date(second * 1000).toISOString(),
    status: 'up',
    a_state: 'up',
    b_state: 'up',
    source: 'trap',
  })
  const rows = withDuration([event(2, 60), event(1, 10)], 100_000)
  expect(rows.map((r) => [r.id, r.ms, r.ongoing])).toEqual([
    [2, 40_000, true],
    [1, 50_000, false],
  ])
})

it('jalur bermasalah tampil lebih dulu', () => {
  const link = (name: string, status: NetworkLink['status'], enabled = true) =>
    ({ name, status, enabled }) as NetworkLink
  const links = [link('b', 'up'), link('a', 'up'), link('x', 'down', false), link('c', 'degraded'), link('d', 'down')]
  expect(worstFirst(links).map((l) => l.name)).toEqual(['d', 'c', 'a', 'b', 'x'])
})

describe('grafik', () => {
  const at = Date.UTC(2026, 11, 25, 3)
  const points = [
    { time: at, rx: -21.4, tx: -3 },
    { time: at + 60_000, rx: null, tx: null },
    { time: at + 120_000, rx: -22, tx: -3.2 },
  ]
  const limits = [
    { value: -24, label: 'Batas peringatan RX', color: '#b7791f' },
    { value: -27.5, label: 'Batas kritis RX', color: '#d03b3b', shade: true },
  ]
  const palette = {
    rx: '#111111',
    tx: '#222222',
    lines: [],
    text: 'black',
    muted: 'gray',
    border: 'gray',
    surface: 'white',
    font: 'sans-serif',
  }
  const build = (given: typeof limits) =>
    seriesOption({
      points,
      domain: [at, at + 120_000],
      days: false,
      look: { names: { rx: 'RX', tx: 'TX' }, format: dbm, floating: true },
      limits: given,
      palette,
    })

  it('memuat garis batas di dalam sumbu yang tidak dimulai dari nol', () => {
    expect(bounds(points, limits)).toEqual([-29, -2])
    expect(bounds(points, [])).toEqual([-23, -2])
  })

  it('tidak menghasilkan batas tak hingga atau tooltip rusak tanpa data', () => {
    expect(bounds([], [])).toEqual([0, 1])
    const { tooltip } = build([]) as { tooltip: { formatter: (items: unknown[]) => string } }
    expect(tooltip.formatter([])).toBe('')
  })

  it('mencerminkan TX ke bawah tanpa menampilkan angka negatif', () => {
    const option = seriesOption({
      points: [{ time: at, rx: 2000, tx: 1000 }, { time: at + 60_000, rx: null, tx: null }],
      domain: [at, at + 60_000],
      days: false,
      look: { names: { rx: 'RX', tx: 'TX' }, format: bps },
      limits: [],
      palette,
      mirror: true,
    })
    expect(option).toMatchObject({
      series: [
        { data: [{ value: [at, 2000] }, { value: [at + 60_000, null] }] },
        { data: [{ value: [at, -1000] }, { value: [at + 60_000, null] }] },
      ],
    })
    const { yAxis, tooltip } = option as {
      yAxis: { min?: number; axisLabel: { formatter: (value: number) => string } }
      tooltip: { formatter: (items: unknown[]) => string }
    }
    expect(yAxis.min).toBeUndefined()
    expect(yAxis.axisLabel.formatter(-1000)).toBe('1 Kbps')
    expect(tooltip.formatter([{ seriesName: 'TX', value: [at, -1000] }])).toContain('<b>1 Kbps</b>')
  })

  it('mencari titik terdekat menurut waktu, bukan nomor urut', () => {
    expect([0, 140, 160, 300, 900].map((time) => nearest([0, 300, 600], time))).toEqual([0, 0, 1, 1, 2])
    expect(nearest([], 5)).toBe(-1)
  })

  it('meringkas nilai yang ada, dengan RX terlemah di dalam bucket', () => {
    expect(stats([-20, null, -22, null], [-21, null, -30, null])).toEqual({ min: -30, avg: -21, max: -20, last: -22 })
    expect(stats([null])).toEqual({ min: null, avg: null, max: null, last: null })
  })

  it('memutus garis pada data kosong dan mengarsir hanya di bawah batas kritis', () => {
    expect(build(limits)).toMatchObject({
      yAxis: { min: -29, max: -2 },
      series: [
        {
          connectNulls: false,
          data: [{ value: [at, -21.4] }, { value: [at + 60_000, null] }, { value: [at + 120_000, -22] }],
          markLine: { data: [{ yAxis: -24 }, { yAxis: -27.5 }] },
          markArea: { data: [[{ yAxis: -27.5 }, { yAxis: -29 }]] },
        },
        { connectNulls: false },
      ],
    })
  })

  it('menghapus garis batas yang sudah dikosongkan', () => {
    expect(build([])).toMatchObject({ series: [{ markLine: { data: [] }, markArea: { data: [] } }, {}] })
  })

  it('menulis waktu tooltip menurut zona waktu server', () => {
    const { tooltip } = build(limits)
    const formatter = (Array.isArray(tooltip) ? tooltip[0] : tooltip)?.formatter
    const text = (formatter as unknown as (items: unknown) => string)([
      { seriesName: 'RX', color: '#111111', value: [at, -21.4] },
      { seriesName: 'TX', color: '#222222', value: [at, null] },
    ])
    expect(text).toContain('25 Des 10:00:00 WIB')
    expect(text).toContain('<b>-21,4 dBm</b>')
    expect(text).toContain('<b>-</b>')
  })
})
