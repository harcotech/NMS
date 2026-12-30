/** Garis kecil tanpa sumbu, hanya untuk melihat arahnya. Angkanya harus sudah tertulis di sampingnya. */
export function Sparkline({ values }: { values: number[] }) {
  if (values.length < 2) return null
  const top = Math.max(...values, 1)
  const line = values
    .map((value, index) => `${((100 * index) / (values.length - 1)).toFixed(2)},${(23 - (22 * value) / top).toFixed(2)}`)
    .join(' L ')
  return (
    <svg viewBox="0 0 100 24" preserveAspectRatio="none" className="h-8 w-full" aria-hidden>
      <path d={`M ${line} L 100,24 L 0,24 Z`} className="fill-chart-1/20" />
      <path d={`M ${line}`} className="fill-none stroke-chart-1" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
    </svg>
  )
}
