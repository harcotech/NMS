import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Wrench } from 'lucide-react'
import { useState } from 'react'

import { SelectField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'
import { api } from '@/lib/api'

const DURATIONS = [
  { value: '30', label: '30 menit' },
  { value: '60', label: '1 jam' },
  { value: '120', label: '2 jam' },
  { value: '240', label: '4 jam' },
  { value: '480', label: '8 jam' },
  { value: '1440', label: '1 hari' },
  { value: '10080', label: '7 hari' },
]

export function MaintenanceButton({ path, name, until }: { path: string; name: string; until: string | null }) {
  const client = useQueryClient()
  const [open, setOpen] = useState(false)
  const [minutes, setMinutes] = useState('60')
  const refresh = () =>
    Promise.all(
      [['device'], ['devices'], ['links']].map((queryKey) => client.invalidateQueries({ queryKey })),
    )
  const start = useMutation({
    mutationFn: () => api.post(`${path}/maintenance`, { duration_minutes: Number(minutes) }),
    onSuccess: async () => {
      await refresh()
      setOpen(false)
    },
  })
  const stop = useMutation({ mutationFn: () => api.delete(`${path}/maintenance`), onSuccess: refresh })
  if (until) {
    return (
      <>
        <Button variant="outline" disabled={stop.isPending} onClick={() => stop.mutate()}>
          <Wrench aria-hidden /> Akhiri maintenance
        </Button>
        <InlineError error={stop.error} />
      </>
    )
  }
  return (
    <>
      <Button variant="outline" onClick={() => setOpen(true)}>
        <Wrench aria-hidden /> Maintenance
      </Button>
      {open && (
        <FormDialog
          title={`Maintenance ${name}`}
          description="Notifikasi ditahan sampai waktunya habis. Alert tetap dicatat, dan gangguan yang belum pulih dikirim setelahnya."
          action="Mulai"
          save={start}
          onClose={() => setOpen(false)}
        >
          <SelectField label="Lama" value={minutes} options={DURATIONS} onChange={setMinutes} />
        </FormDialog>
      )}
    </>
  )
}
