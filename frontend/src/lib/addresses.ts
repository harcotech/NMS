import type { AddressState, IpAddress } from '@/lib/api'

/** Semua alamat di jaringan /24 sampai /30, termasuk alamat jaringan di awal dan broadcast di akhir. */
export function hosts(cidr: string): string[] {
  const [base = '', bits] = cidr.split('/')
  const dot = base.lastIndexOf('.') + 1
  const first = Number(base.slice(dot))
  return Array.from({ length: 2 ** (32 - Number(bits)) }, (_, n) => `${base.slice(0, dot)}${first + n}`)
}

export const STATES: Record<AddressState, { label: string; dot: string }> = {
  monitored: { label: 'Dipantau', dot: 'bg-[#0ca30c]' },
  recorded: { label: 'Dicatat manual', dot: 'bg-primary dark:bg-blue-400' },
  unrecorded: { label: 'Belum dicatat', dot: 'bg-amber-400' },
}

export function addressName(item: IpAddress): string {
  return item.name ?? 'Tidak dikenal'
}

export function matches(item: IpAddress, search: string): boolean {
  const words = search.trim().toLowerCase()
  const text = [item.address, addressName(item), item.kind, item.pop_name, item.notes, item.mac]
  return text.some((value) => value?.toLowerCase().includes(words))
}
