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
import { useEffect, useRef } from 'react'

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

function readPalette(): Palette {
  const style = getComputedStyle(document.documentElement)
  const color = (name: string) => style.getPropertyValue(name).trim()
  return {
    rx: color('--chart-1'),
    tx: color('--chart-2'),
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
}: {
  build: (palette: Palette) => ChartOption
  label: string
  className?: string
}) {
  const box = useRef<HTMLDivElement>(null)
  const chart = useRef<EChartsType>(null)
  const theme = useTheme((s) => s.theme)

  useEffect(() => {
    const element = box.current
    if (!element) return
    const instance = init(element)
    chart.current = instance
    const observer = new ResizeObserver(() => instance.resize())
    observer.observe(element)
    // ECharts menahan semua gulir di atas grafik, padahal hanya Ctrl + gulir yang dipakai untuk zoom.
    const letPageScroll = (event: WheelEvent) => {
      if (!event.ctrlKey) event.stopPropagation()
    }
    element.addEventListener('wheel', letPageScroll, { capture: true, passive: true })
    return () => {
      element.removeEventListener('wheel', letPageScroll, { capture: true })
      observer.disconnect()
      instance.dispose()
      chart.current = null
    }
  }, [])

  // `theme` tidak dibaca langsung, tetapi menentukan isi variabel CSS.
  useEffect(() => {
    chart.current?.setOption(build(readPalette()))
  }, [build, theme])

  return <div ref={box} role="img" aria-label={label} className={className} />
}
