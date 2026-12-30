// @vitest-environment node
import { LineChart } from 'echarts/charts'
import { GridComponent, MarkAreaComponent } from 'echarts/components'
import { init, use as register } from 'echarts/core'
import { SVGRenderer } from 'echarts/renderers'
import { expect, it } from 'vitest'

import { alertUrl, latency } from '@/lib/format'
import { affected } from '@/lib/live'
import { linesOption, seriesOption } from '@/lib/series-option'
import { certDays, checkSpans, endpoint, loss, outages, percent, tally } from '@/lib/services'

register([LineChart, GridComponent, MarkAreaComponent, SVGRenderer])

it('uptime tidak pernah dibulatkan naik menjadi 100%', () => {
  expect([null, 0, 99.999, 100].map(percent)).toEqual(['-', '0%', '99,99%', '100%'])
})

it('alamat, respons, dan tautan alert', () => {
  expect(endpoint({ kind: 'http', target: 'https://contoh.id', port: null })).toBe('https://contoh.id')
  expect(endpoint({ kind: 'tcp', target: '10.0.0.1', port: 22 })).toBe('10.0.0.1:22')
  expect(endpoint({ kind: 'tcp', target: '2001:db8::1', port: 22 })).toBe('[2001:db8::1]:22')
  const probe = { kind: 'netwatch', target: 'Meta', port: null, device_name: 'Pusat' } as const
  expect(endpoint({ ...probe, probe_kind: 'icmp', probe_host: '8.8.8.8' })).toBe('Ping 8.8.8.8 dari Pusat')
  // Sudah tidak ada di router.
  expect(endpoint({ ...probe, probe_kind: null, probe_host: null })).toBe('Meta dari Pusat')
  expect([null, 0, 0.01, 12.34, 100].map(loss)).toEqual(['-', '0%', '0,1%', '12,4%', '100%'])
  expect([null, 0.42, 128.6].map(latency)).toEqual(['-', '0,4 ms', '129 ms'])
  expect(alertUrl({ device_id: 'd', service_id: null })).toBe('/devices/d')
  expect(alertUrl({ device_id: null, service_id: 's' })).toBe('/services/s')
})

it('sisa hari sertifikat', () => {
  const now = Date.parse('2026-12-26T00:00:00Z')
  expect(certDays({ cert_expires_at: null }, now)).toBeNull()
  expect(certDays({ cert_expires_at: '2027-01-02T01:00:00Z' }, now)).toBe(7)
  expect(certDays({ cert_expires_at: '2026-12-25T23:00:00Z' }, now)).toBe(-1)
})

it('gangguan yang berurutan menjadi satu rentang', () => {
  const at = (minute: number, failures: number) => ({ at: new Date(minute * 60_000).toISOString(), failures })
  const points = [at(0, 0), at(1, 1), at(2, 2), at(3, 0), at(5, 1)]
  expect(outages(points, 60_000)).toEqual([
    [60_000, 180_000],
    [300_000, 360_000],
  ])
  expect(outages([], 60_000)).toEqual([])
})

it('event layanan memuat ulang data layanan', () => {
  expect(affected({ type: 'service', service_id: 'x' })).toEqual([['summary'], ['services']])
  expect(affected({ type: 'service_alerts', service_id: 'x' })).toEqual([['summary'], ['services'], ['service-board'], ['alerts']])
})

it('grafik satu seri mengarsir waktu gangguan', () => {
  const option = seriesOption({
    points: [{ time: 0, rx: 20, tx: null }, { time: 60_000, rx: null, tx: null }, { time: 120_000, rx: 25, tx: null }],
    domain: [0, 120_000],
    days: false,
    look: { names: { rx: 'Waktu respons' }, format: latency },
    limits: [],
    outages: [[60_000, 120_000]],
    palette: { rx: '#111111', tx: '#222222', lines: [], text: '#000', muted: '#888', border: '#888', surface: '#fff', font: 'sans-serif' },
  })
  expect(option.series).toHaveLength(1)
  const chart = init(null, null, { renderer: 'svg', ssr: true, width: 600, height: 400 })
  chart.setOption(option)
  expect(chart.renderToSVGString()).toContain('#d03b3b')
  chart.dispose()
})

const MINUTE = 60_000
const FROM = Date.UTC(2026, 11, 30, 10)
const point = (minute: number, failures = 0, checks = 1) => ({
  at: new Date(FROM + minute * MINUTE).toISOString(),
  latency_ms: null,
  checks,
  failures,
})

it('pita layanan menggabungkan hasil yang sama dan tidak menutupi pemeriksaan yang hilang', () => {
  const show = (points: ReturnType<typeof point>[], interval_sec = 60) =>
    checkSpans({ points, interval_sec }, MINUTE, FROM, FROM + 20 * MINUTE).map(({ status, from, to }) => [
      status,
      (from - FROM) / MINUTE,
      (to - FROM) / MINUTE,
    ])
  // Menit 5 sampai 14 tidak ada pemeriksaan: NMS mati, bukan layanannya.
  const points = [point(1), point(2), point(3, 1, 3), point(4, 2, 2), point(5, 1), ...[15, 16, 17, 18, 19].map((n) => point(n))]
  expect(show(points)).toEqual([
    ['up', 0, 3],
    ['degraded', 3, 4],
    ['down', 4, 7],
    ['unknown', 7, 15],
    ['up', 15, 20],
  ])
  // Diperiksa tiap 5 menit: jarak antar-pemeriksaannya wajar.
  expect(show([point(3), point(8), point(13), point(18)], 300)).toEqual([['up', 0, 20]])
  expect(show([])).toEqual([['unknown', 0, 20]])
  expect(tally(points)).toEqual({ checks: 13, failures: 4, uptime: (100 * 9) / 13 })
  expect(tally([]).uptime).toBeNull()
})

it('nama layanan di tooltip grafik tidak dibaca sebagai HTML', () => {
  const option = linesOption({
    lines: [{ id: '1', name: '<img src=x onerror=alert(1)>', slot: 0, points: [{ time: FROM, rx: 12, tx: null }] }],
    domain: [FROM, FROM + MINUTE],
    days: false,
    format: latency,
    palette: { rx: '#111111', tx: '#222222', lines: ['#333333'], text: '#000', muted: '#888', border: '#888', surface: '#fff', font: 'sans-serif' },
  })
  const [series] = [option.series].flat()
  expect(series?.color).toBe('#333333')
  const { formatter } = option.tooltip as { formatter: (items: unknown) => string }
  const html = formatter([{ seriesName: series?.name, color: '#333333', value: [FROM, 12] }])
  expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;')
  expect(html).not.toContain('<img')
  expect(html).toContain('12 ms')
})
