type Cell = string | number | null

/** Teks yang diawali karakter rumus dinetralkan supaya tidak dijalankan Excel. */
function escape(cell: Cell): string {
  if (cell == null) return ''
  if (typeof cell === 'number') return String(cell)
  const text = /^[=+\-@\t\r]/.test(cell) ? `'${cell}` : cell
  return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text
}

export function toCsv(rows: Cell[][]): string {
  return rows.map((row) => row.map(escape).join(',')).join('\r\n') + '\r\n'
}

export function save(name: string, url: string) {
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
}

export function download(name: string, csv: string) {
  // BOM membuat Excel membacanya sebagai UTF-8.
  const url = URL.createObjectURL(new Blob(['\uFEFF', csv], { type: 'text/csv;charset=utf-8' }))
  save(name, url)
  URL.revokeObjectURL(url)
}
