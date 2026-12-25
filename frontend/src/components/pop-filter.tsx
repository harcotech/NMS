import { useQuery } from '@tanstack/react-query'

import { SelectField } from '@/components/fields'
import { fetchAll, type Pop } from '@/lib/api'

export const ALL = 'all'

export function PopFilter({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const pops = useQuery({ queryKey: ['pops', 'all'], queryFn: () => fetchAll<Pop>('/pops') })
  const options = (pops.data ?? []).map((pop) => ({ value: pop.id, label: pop.name }))
  return (
    <SelectField
      label="POP"
      hideLabel
      value={value}
      options={[{ value: ALL, label: 'Semua POP' }, ...options]}
      onChange={onChange}
    />
  )
}
