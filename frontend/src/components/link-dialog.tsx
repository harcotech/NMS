import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { SelectField, TextField, Toggle } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { InlineError } from '@/components/states'
import { api, type Device, fetchAll, fieldErrors, type Interface, type NetworkLink } from '@/lib/api'

const MODES = [
  { value: 'any_side_down', label: 'Begitu salah satu sisi down' },
  { value: 'both_down_only', label: 'Hanya bila kedua sisi down' },
] as const

export function LinkDialog({ link, onClose }: { link?: NetworkLink; onClose: () => void }) {
  const client = useQueryClient()
  const [name, setName] = useState(link?.name ?? '')
  const [a, setA] = useState({ device: link?.a.device_id ?? '', port: link?.a.interface_id ?? '' })
  const [b, setB] = useState({ device: link?.b.device_id ?? '', port: link?.b.interface_id ?? '' })
  const [mode, setMode] = useState<NetworkLink['notify_mode']>(link?.notify_mode ?? 'any_side_down')
  const [enabled, setEnabled] = useState(link?.enabled ?? true)
  const devices = useQuery({ queryKey: ['devices', 'all'], queryFn: () => fetchAll<Device>('/devices') })
  const save = useMutation({
    mutationFn: async () => {
      const ports = { a_interface_id: a.port, b_interface_id: b.port }
      const body = { name: name.trim(), notify_mode: mode, enabled, ...ports }
      await (link ? api.patch(`/links/${link.id}`, body) : api.post('/links', body))
    },
    onSuccess: async () => {
      await Promise.all(
        [['links'], ['summary']].map((queryKey) => client.invalidateQueries({ queryKey })),
      )
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const side = { devices: devices.data ?? [] }
  return (
    <FormDialog
      title={link ? `Ubah ${link.name}` : 'Tambah jalur'}
      description="Jalur memasangkan dua port di dua switch yang berbeda. Satu port hanya untuk satu jalur."
      save={save}
      ready={a.port !== '' && b.port !== ''}
      onClose={onClose}
    >
      <TextField
        label="Nama"
        required
        maxLength={128}
        placeholder="POP Pamah -> POP Mahadir"
        value={name}
        error={errors.name}
        onChange={(e) => setName(e.target.value)}
      />
      <InlineError error={devices.error} />
      <SideFields label="Sisi A" {...side} value={a} error={errors.a_interface_id} onChange={setA} />
      <SideFields label="Sisi B" {...side} value={b} error={errors.b_interface_id} onChange={setB} />
      <SelectField label="Kirim notifikasi" value={mode} options={MODES} onChange={setMode} />
      <Toggle label="Pantau jalur ini" checked={enabled} onChange={setEnabled} />
    </FormDialog>
  )
}

interface Side {
  device: string
  port: string
}

function SideFields({
  label,
  devices,
  value,
  error,
  onChange,
}: {
  label: string
  devices: Device[]
  value: Side
  error: string | undefined
  onChange: (side: Side) => void
}) {
  const ports = useQuery({
    queryKey: ['device', value.device, 'interfaces', 'all'],
    enabled: value.device !== '',
    queryFn: () => fetchAll<Interface>(`/devices/${value.device}/interfaces`),
  })
  return (
    <fieldset className="space-y-3 rounded-lg border p-3">
      <legend className="px-1 text-sm font-medium">{label}</legend>
      <div className="grid gap-3 sm:grid-cols-2">
        <SelectField
          label="Switch"
          value={value.device}
          options={devices.map((d) => ({
            value: d.id,
            label: d.pop_name ? `${d.name} (${d.pop_name})` : d.name,
          }))}
          onChange={(device) => onChange({ device, port: '' })}
        />
        <SelectField
          label="Port"
          value={value.port}
          disabled={!ports.data}
          options={(ports.data ?? []).map((p) => ({
            value: p.id,
            label: [p.if_name ?? p.if_descr ?? `#${p.if_index}`, p.if_alias].filter(Boolean).join(' - '),
          }))}
          onChange={(port) => onChange({ ...value, port })}
        />
      </div>
      {ports.data?.length === 0 && (
        <p className="text-xs text-muted-foreground">Switch ini belum pernah berhasil dipoll.</p>
      )}
      <InlineError error={ports.error} />
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </fieldset>
  )
}
