import type {
  DataZoomComponentOption,
  GridComponentOption,
  LegendComponentOption,
  LineSeriesOption,
  TooltipComponentOption,
} from 'echarts'
import type { ComposeOption } from 'echarts/core'

import { axisTime, bps, dateTime, stamp } from '@/lib/format'
import { type ChartPoint, isolated } from '@/lib/series'

export type ChartOption = ComposeOption<
  | DataZoomComponentOption
  | GridComponentOption
  | LegendComponentOption
  | LineSeriesOption
  | TooltipComponentOption
>

type Area = NonNullable<NonNullable<LineSeriesOption['markArea']>['data']>[number]

export interface Limit {
  value: number
  label: string
  color: string
  /** Arsir daerah di bawah batas ini. */
  shade?: boolean
  /** Label di awal garis, supaya tidak bertumpuk dengan label batas yang berdekatan. */
  start?: boolean
}

export interface Look {
  /** Tanpa `tx`, grafiknya hanya berisi satu seri. */
  names: { rx: string; tx?: string }
  format: (value: number | null) => string
  /** Untuk nilai seperti dBm, yang tidak dimulai dari nol. */
  floating?: boolean
  /** Ujung atas sumbu, mis. 100 untuk persen. */
  max?: number
}

export const TRAFFIC_LOOK: Look = { names: { rx: 'Masuk (RX)', tx: 'Keluar (TX)' }, format: bps }

/** Kanvas tidak mengenal variabel CSS, jadi nilainya dibaca dulu dari tema yang aktif. */
export interface Palette {
  /** Warna seri berformat `#rrggbb`. */
  rx: string
  tx: string
  /** Untuk grafik dengan banyak garis. */
  lines: string[]
  text: string
  muted: string
  border: string
  surface: string
  font: string
}

/** Batas sumbu untuk nilai yang tidak dimulai dari nol, selalu memuat semua garis batas. */
export function bounds(points: ChartPoint[], limits: Limit[]): [number, number] {
  const values = [...points.flatMap((p) => [p.rx, p.tx]), ...limits.map((l) => l.value)].filter(
    (value) => value != null,
  )
  if (values.length === 0) return [0, 1]
  return [Math.floor(Math.min(...values) - 1), Math.ceil(Math.max(...values) + 1)]
}

export function seriesOption({
  points,
  domain,
  days,
  look,
  limits,
  outages = [],
  palette,
  mirror = false,
  compact = false,
}: {
  points: ChartPoint[]
  domain: [number, number]
  days: boolean
  look: Look
  limits: Limit[]
  /** Rentang waktu gangguan, diarsir merah. */
  outages?: [number, number][]
  palette: Palette
  /** RX ke atas dan TX ke bawah garis nol. Hanya untuk nilai yang tidak pernah negatif. */
  mirror?: boolean
  /** Tanpa slider zoom, untuk panel kecil. */
  compact?: boolean
}): ChartOption {
  const [low, high] = look.floating ? bounds(points, limits) : [mirror ? undefined : 0, look.max]
  const format = mirror ? (value: number | null) => look.format(value == null ? null : Math.abs(value)) : look.format
  const line = (key: 'rx' | 'tx'): LineSeriesOption => {
    const color = palette[key]
    const down = mirror && key === 'tx'
    return {
      id: key,
      type: 'line',
      name: look.names[key] ?? '',
      color,
      connectNulls: false,
      // Hanya bekerja bila titiknya lebih rapat daripada piksel layar.
      sampling: 'lttb',
      lineStyle: { width: 2, color },
      areaStyle: {
        origin: mirror ? 'auto' : 'start',
        color: {
          type: 'linear',
          x: 0,
          y: down ? 1 : 0,
          x2: 0,
          y2: down ? 0 : 1,
          colorStops: [
            { offset: 0, color: `${color}33` },
            { offset: 1, color: `${color}00` },
          ],
        },
      },
      // Titik biasa baru tampak saat disorot; titik tanpa tetangga selalu tampak karena tidak punya garis.
      showAllSymbol: true,
      symbol: 'circle',
      symbolSize: 8,
      itemStyle: { color, opacity: 0 },
      emphasis: { scale: false, itemStyle: { color, opacity: 1 }, lineStyle: { width: 2 } },
      data: points.map((point, index) => {
        const value = point[key]
        return {
          value: [point.time, down && value != null ? -value : value] as [number, number],
          ...(isolated(points, index, key) && { itemStyle: { color, opacity: 1 } }),
        }
      }),
    }
  }
  const rx = line('rx')
  // Selalu dikirim, supaya batas yang dihapus ikut hilang dari grafik.
  rx.markLine = {
    silent: true,
    symbol: 'none',
    data: limits.map(({ value, label, color, shade, start = shade }) => ({
      yAxis: value,
      lineStyle: { color, type: 'dashed', width: 1.5 },
      label: {
        formatter: label,
        // Di sisi berlawanan, supaya kedua label tidak bertumpuk bila batasnya berdekatan.
        position: start ? 'insideStartTop' : 'insideEndTop',
        color: palette.text,
        textBorderColor: palette.surface,
        textBorderWidth: 3,
        fontSize: 11,
      },
    })),
  }
  rx.markArea = {
    silent: true,
    data: [
      ...limits
        .filter((limit) => limit.shade)
        .map(({ value, color }): Area => [{ yAxis: value, itemStyle: { color, opacity: 0.08 } }, { yAxis: low }]),
      ...outages.map(([from, to]): Area => [
        { xAxis: from, itemStyle: { color: '#d03b3b', opacity: 0.2 } },
        { xAxis: to },
      ]),
    ],
  }
  return {
    ...frame({ domain, days, format, low, high, legend: look.names.tx !== undefined, palette, compact }),
    series: look.names.tx === undefined ? [rx] : [rx, line('tx')],
  }
}

/** Sumbu, tooltip, dan zoom yang sama untuk semua grafik waktu. */
export function frame({
  domain,
  days,
  format,
  low,
  high,
  legend,
  palette,
  compact,
}: {
  domain: [number, number]
  days: boolean
  format: Look['format']
  low: number | undefined
  high: number | undefined
  legend: boolean
  palette: Palette
  compact: boolean
}): ChartOption {
  const axisLabel = { color: palette.muted, fontSize: 12 }
  return {
    animation: false,
    textStyle: { fontFamily: palette.font },
    grid: { top: legend ? 36 : 12, right: compact ? 12 : 24, bottom: compact ? 28 : 84, left: compact ? 68 : 76 },
    legend: {
      show: legend,
      top: 0,
      left: 0,
      icon: 'roundRect',
      itemWidth: 16,
      itemHeight: 3,
      // Tanpa ini tandanya ikut tembus pandang seperti titik seri.
      itemStyle: { opacity: 1 },
      inactiveColor: palette.muted,
      textStyle: { color: palette.text, fontSize: 13 },
    },
    tooltip: {
      trigger: 'axis',
      confine: true,
      transitionDuration: 0,
      backgroundColor: palette.surface,
      borderColor: palette.border,
      textStyle: { color: palette.text, fontSize: 13 },
      axisPointer: {
        type: 'cross',
        lineStyle: { color: palette.muted },
        crossStyle: { color: palette.muted },
        label: { color: palette.text, backgroundColor: palette.surface, borderColor: palette.border, borderWidth: 1 },
      },
      formatter: (params) => tooltip(Array.isArray(params) ? params : [params], format),
    },
    xAxis: {
      type: 'time',
      min: domain[0],
      max: domain[1],
      axisLine: { show: false },
      axisTick: { show: false },
      splitLine: { show: false },
      axisLabel: {
        ...axisLabel,
        hideOverlap: true,
        showMinLabel: false,
        showMaxLabel: false,
        formatter: (time: number) => axisTime(time, days),
      },
      axisPointer: { label: { formatter: ({ value }) => stamp(Number(value)) } },
    },
    yAxis: {
      type: 'value',
      min: low,
      max: high,
      minInterval: 1,
      splitNumber: 4,
      axisLine: { show: false },
      axisTick: { show: false },
      splitLine: { lineStyle: { color: palette.border } },
      axisLabel: { ...axisLabel, formatter: (value: number) => format(value) },
      axisPointer: { label: { formatter: ({ value }) => format(Number(value)) } },
    },
    // `start` dan `end` sengaja tidak diisi: data baru tidak boleh mengembalikan zoom pengguna.
    dataZoom: [
      {
        id: 'inside',
        type: 'inside',
        filterMode: 'none',
        // Gulir biasa tetap menggulir halaman.
        zoomOnMouseWheel: 'ctrl',
        moveOnMouseWheel: false,
        preventDefaultMouseMove: false,
      },
      ...(compact ? [] : [slider(palette)]),
    ],
  }
}

function slider(palette: Palette): DataZoomComponentOption {
  return {
    id: 'slider',
    type: 'slider',
    filterMode: 'none',
    height: 24,
    bottom: 8,
    borderColor: palette.border,
    fillerColor: `${palette.rx}22`,
    dataBackground: { lineStyle: { color: palette.muted, opacity: 0.5 }, areaStyle: { color: palette.muted, opacity: 0.1 } },
    selectedDataBackground: { lineStyle: { color: palette.rx }, areaStyle: { color: palette.rx, opacity: 0.1 } },
    handleStyle: { color: palette.surface, borderColor: palette.muted },
    moveHandleStyle: { color: palette.muted, opacity: 0.4 },
    textStyle: { color: palette.text, fontSize: 11 },
    labelFormatter: (time: number) => dateTime(time),
  }
}

export interface Line {
  id: string
  name: string
  /** Urutan warna di `Palette.lines`; tanpa ini memakai warna teks. */
  slot?: number
  /** Nilainya di `rx`. */
  points: ChartPoint[]
}

/** Banyak garis dengan satuan yang sama, mis. waktu respons semua layanan. */
export function linesOption({
  lines,
  domain,
  days,
  format,
  palette,
}: {
  lines: Line[]
  domain: [number, number]
  days: boolean
  format: Look['format']
  palette: Palette
}): ChartOption {
  return {
    ...frame({ domain, days, format, low: 0, high: undefined, legend: false, palette, compact: true }),
    series: lines.map(({ id, name, slot, points }): LineSeriesOption => {
      const color = (slot === undefined ? undefined : palette.lines[slot]) ?? palette.text
      return {
        id,
        type: 'line',
        name,
        color,
        connectNulls: false,
        sampling: 'lttb',
        lineStyle: { width: 2, color },
        showAllSymbol: true,
        symbol: 'circle',
        symbolSize: 8,
        itemStyle: { color, opacity: 0 },
        emphasis: { scale: false, itemStyle: { color, opacity: 1 }, lineStyle: { width: 2 } },
        data: points.map((point, index) => ({
          value: [point.time, point.rx] as [number, number],
          ...(isolated(points, index, 'rx') && { itemStyle: { color, opacity: 1 } }),
        })),
      }
    }),
  }
}

interface Item {
  seriesName?: string
  color?: unknown
  value?: unknown
}

const ENTITY: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }

/** Tooltip ECharts berupa HTML, sedangkan nama layanan diketik pengguna. */
function escaped(text: string): string {
  return text.replaceAll(/[&<>"']/g, (char) => ENTITY[char] ?? char)
}

function tooltip(items: Item[], format: Look['format']): string {
  if (items.length === 0) return ''
  const at = (item: Item | undefined, index: number): unknown =>
    Array.isArray(item?.value) ? item.value[index] : undefined
  const rows = items.map((item) => {
    const value = at(item, 1)
    const mark = `<span style="display:inline-block;width:12px;height:3px;border-radius:2px;vertical-align:middle;margin-right:6px;background:${String(item.color)}"></span>`
    return `<div style="display:flex;justify-content:space-between;gap:16px"><span>${mark}${escaped(item.seriesName ?? '')}</span><b>${format(typeof value === 'number' ? value : null)}</b></div>`
  })
  return `<div style="margin-bottom:4px">${stamp(Number(at(items[0], 0)))}</div>${rows.join('')}`
}
