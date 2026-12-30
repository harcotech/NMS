// @vitest-environment node
import { LineChart } from 'echarts/charts'
import { GridComponent } from 'echarts/components'
import { init, use as register } from 'echarts/core'
import { SVGRenderer } from 'echarts/renderers'
import { expect, it } from 'vitest'

import { bps } from '@/lib/format'
import { seriesOption } from '@/lib/series-option'

register([LineChart, GridComponent, SVGRenderer])

const HEIGHT = 400

it('melepas batas nol saat Cermin dinyalakan di grafik yang sama, lalu memasangnya lagi', () => {
  const chart = init(null, null, { renderer: 'svg', ssr: true, width: 600, height: HEIGHT })
  const bottom = (mirror: boolean) => {
    const option = seriesOption({
      points: [{ time: 0, rx: 2000, tx: 1000 }, { time: 60_000, rx: 1500, tx: 900 }],
      domain: [0, 60_000],
      days: false,
      look: { names: { rx: 'RX', tx: 'TX' }, format: bps },
      limits: [],
      palette: { rx: '#111111', tx: '#222222', lines: [], text: '#000', muted: '#888', border: '#888', surface: '#fff', font: 'sans-serif' },
      mirror,
    })
    chart.setOption(option)
    const grid = option.grid as { bottom: number }
    return Number(chart.convertFromPixel({ yAxisIndex: 0 }, HEIGHT - grid.bottom))
  }
  expect(bottom(false)).toBeCloseTo(0)
  expect(bottom(true)).toBeLessThanOrEqual(-1000)
  expect(bottom(false)).toBeCloseTo(0)
  chart.dispose()
})
