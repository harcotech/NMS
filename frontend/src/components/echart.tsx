import { LineChart } from 'echarts/charts'
import {
  DataZoomComponent,
  GridComponent,
  LegendComponent,
  MarkAreaComponent,
  MarkLineComponent,
  TooltipComponent,
} from 'echarts/components'
import { type EChartsType, init, use as register } from 'echarts/core'
import { CanvasRenderer } from 'echarts/renderers'
import { type Ref, useEffect, useImperativeHandle, useRef } from 'react'

import { nearest } from '@/lib/series'
import type { ChartOption, Palette } from '@/lib/series-option'
import { useTheme } from '@/lib/theme'

register([
  LineChart,
  TooltipComponent,
  GridComponent,
  LegendComponent,
  MarkLineComponent,
  MarkAreaComponent,
  DataZoomComponent,
  CanvasRenderer,
])

/**
 * Semua grafik di halaman, dengan waktu tiap titiknya. Crosshair dan zoom grafik yang sedang dipakai diikuti grafik lain.
 * `echarts.connect` tidak dipakai karena mencocokkan nomor urut titik, padahal jarak titik trafik dan redaman berbeda.
 */
const charts = new Map<EChartsType, number[]>()
let active: EChartsType | undefined

type Action = Parameters<EChartsType['dispatchAction']>[0]

const LEAVE: Action = { type: 'updateAxisPointer', currTrigger: 'leave' }

function follow(source: EChartsType, action: (times: number[]) => Action) {
  if (source !== active) return
  for (const [chart, times] of charts) {
    if (chart !== source) chart.dispatchAction(action(times))
  }
}

function share(source: EChartsType) {
  source.on('updateAxisPointer', (event) => {
    const { axesInfo } = event as { axesInfo?: { axisDim: string; value: number }[] }
    const x = axesInfo?.find((axis) => axis.axisDim === 'x')
    follow(source, (times) => {
      const dataIndex = x ? nearest(times, x.value) : -1
      // Grafik tanpa titik tidak punya apa pun untuk ditunjuk.
      return dataIndex < 0 ? LEAVE : { type: 'updateAxisPointer', seriesIndex: 0, dataIndex }
    })
  })
  source.on('datazoom', () => {
    const [zoom] = source.getOption().dataZoom as { start: number; end: number }[]
    if (zoom) follow(source, () => ({ type: 'dataZoom', start: zoom.start, end: zoom.end }))
  })
}

export interface ChartHandle {
  /** Gambar PNG sebagai data URL, tanpa slider zoom. */
  png: () => string | undefined
}

function readPalette(): Palette {
  const style = getComputedStyle(document.documentElement)
  const color = (name: string) => style.getPropertyValue(name).trim()
  return {
    rx: color('--chart-1'),
    tx: color('--chart-2'),
    lines: [1, 2, 3, 4, 5, 6].map((slot) => color(`--chart-${slot}`)),
    text: color('--foreground'),
    muted: color('--muted-foreground'),
    border: color('--border'),
    surface: color('--popover'),
    font: style.fontFamily,
  }
}

/**
 * Pembungkus ECharts. Muat lewat `lazy()`, karena pustakanya besar.
 * Opsi baru digabung ke yang lama supaya zoom pengguna bertahan; ganti `key` untuk memulai dari awal.
 */
export default function EChart({
  build,
  label,
  className,
  resets,
  ref,
}: {
  build: (palette: Palette) => ChartOption
  label: string
  className?: string
  /** Zoom kembali ke rentang penuh setiap angka ini berubah. */
  resets: number
  ref?: Ref<ChartHandle>
}) {
  const box = useRef<HTMLDivElement>(null)
  const chart = useRef<EChartsType>(null)
  const theme = useTheme((s) => s.theme)

  useEffect(() => {
    const element = box.current
    if (!element) return
    const instance = init(element)
    chart.current = instance
    charts.set(instance, [])
    share(instance)
    const activate = () => {
      active = instance
    }
    const leave = () => follow(instance, () => LEAVE)
    element.addEventListener('pointerenter', activate)
    element.addEventListener('pointerleave', leave)
    const observer = new ResizeObserver(() => instance.resize())
    observer.observe(element)
    // ECharts menahan semua gulir di atas grafik, padahal hanya Ctrl + gulir yang dipakai untuk zoom.
    const letPageScroll = (event: WheelEvent) => {
      if (!event.ctrlKey) event.stopPropagation()
    }
    element.addEventListener('wheel', letPageScroll, { capture: true, passive: true })
    return () => {
      element.removeEventListener('wheel', letPageScroll, { capture: true })
      element.removeEventListener('pointerenter', activate)
      element.removeEventListener('pointerleave', leave)
      charts.delete(instance)
      if (active === instance) active = undefined
      observer.disconnect()
      instance.dispose()
      chart.current = null
    }
  }, [])

  // `theme` tidak dibaca langsung, tetapi menentukan isi variabel CSS.
  useEffect(() => {
    const instance = chart.current
    if (!instance) return
    const option = build(readPalette())
    // Seri yang tidak ada lagi di opsi baru harus hilang, bukan digabung.
    instance.setOption(option, { replaceMerge: ['series'] })
    const [series] = [option.series].flat()
    charts.set(instance, (series?.data ?? []).map((point) => (point as { value: [number, number] }).value[0]))
  }, [build, theme])

  useEffect(() => {
    if (resets > 0) chart.current?.dispatchAction({ type: 'dataZoom', start: 0, end: 100 })
  }, [resets])

  useImperativeHandle(ref, () => ({
    png: () =>
      chart.current?.getDataURL({
        type: 'png',
        pixelRatio: 2,
        backgroundColor: readPalette().surface,
        excludeComponents: ['dataZoom'],
      }),
  }))

  return <div ref={box} role="img" aria-label={label} className={className} />
}
