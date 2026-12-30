// @vitest-environment node
import { LineChart } from 'echarts/charts'
import { GridComponent, MarkAreaComponent } from 'echarts/components'
import { init, use as register } from 'echarts/core'
import { SVGRenderer } from 'echarts/renderers'
import { expect, it } from 'vitest'

import { alertUrl, latency } from '@/lib/format'
import { affected } from '@/lib/live'
import { seriesOption } from '@/lib/series-option'
import { certDays, endpoint, loss, outages, percent } from '@/lib/services'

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
  expect(affected({ type: 'service_alerts', service_id: 'x' })).toEqual([['summary'], ['services'], ['alerts']])
})

it('grafik satu seri mengarsir waktu gangguan', () => {
  const option = seriesOption({
    points: [{ time: 0, rx: 20, tx: null }, { time: 60_000, rx: null, tx: null }, { time: 120_000, rx: 25, tx: null }],
    domain: [0, 120_000],
    days: false,
    look: { names: { rx: 'Waktu respons' }, format: latency },
    limits: [],
    outages: [[60_000, 120_000]],
    palette: { rx: '#111111', tx: '#222222', text: '#000', muted: '#888', border: '#888', surface: '#fff', font: 'sans-serif' },
  })
  expect(option.series).toHaveLength(1)
  const chart = init(null, null, { renderer: 'svg', ssr: true, width: 600, height: 400 })
  chart.setOption(option)
  expect(chart.renderToSVGString()).toContain('#d03b3b')
  chart.dispose()
})
