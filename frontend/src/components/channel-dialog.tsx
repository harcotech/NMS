import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { SelectField, TextField, Toggle } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { api, type Channel, fieldErrors, type Severity } from '@/lib/api'

const PROVIDERS = [
  { value: 'waha', label: 'WhatsApp (WAHA)' },
  { value: 'telegram', label: 'Telegram' },
] as const
const SEVERITIES: { value: Severity; label: string }[] = [
  { value: 'critical', label: 'Kritis saja' },
  { value: 'warning', label: 'Peringatan dan kritis' },
  { value: 'info', label: 'Semua' },
]

export function ChannelDialog({ channel, onClose }: { channel?: Channel; onClose: () => void }) {
  const client = useQueryClient()
  const [provider, setProvider] = useState<Channel['provider']>(channel?.provider ?? 'waha')
  const [severity, setSeverity] = useState<Severity>(channel?.min_severity ?? 'critical')
  const [fallback, setFallback] = useState(channel?.is_fallback ?? false)
  const [enabled, setEnabled] = useState(channel?.enabled ?? true)
  const [form, setForm] = useState({
    name: channel?.name ?? '',
    target: channel?.target ?? '',
    session: channel?.session ?? 'default',
    base_url: '',
    secret: '',
  })
  const waha = provider === 'waha'
  const save = useMutation({
    mutationFn: async () => {
      const body = {
        name: form.name.trim(),
        target: form.target.trim(),
        min_severity: severity,
        is_fallback: fallback,
        enabled,
        // Yang kosong tidak dikirim, jadi nilai lama tetap dipakai.
        ...(waha && { session: form.session.trim() }),
        ...(waha && form.base_url && { base_url: form.base_url.trim() }),
        ...(form.secret && { secret: form.secret }),
      }
      if (channel) await api.patch(`/notifications/channels/${channel.id}`, body)
      else await api.post('/notifications/channels', { ...body, provider })
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['notifications'] })
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const text = (key: keyof typeof form) => ({
    value: form[key],
    error: errors[key],
    onChange: (e: { target: { value: string } }) => setForm({ ...form, [key]: e.target.value }),
  })
  const keep = channel?.has_secret ? 'Kosongkan bila tidak diganti.' : undefined
  return (
    <FormDialog
      title={channel ? `Ubah ${channel.name}` : 'Tambah kanal'}
      description="Alamat dan token disimpan terenkripsi dan tidak pernah ditampilkan lagi."
      save={save}
      onClose={onClose}
    >
      <SelectField
        label="Layanan"
        value={provider}
        options={PROVIDERS}
        disabled={!!channel}
        onChange={setProvider}
      />
      <TextField label="Nama" required maxLength={128} placeholder="Grup NOC" {...text('name')} />
      <TextField
        label={waha ? 'ID grup atau nomor WhatsApp' : 'Chat ID Telegram'}
        required
        maxLength={128}
        hint={waha ? 'Grup berakhiran @g.us' : undefined}
        {...text('target')}
      />
      {waha && (
        <div className="grid gap-4 sm:grid-cols-[1fr_9rem]">
          <TextField
            label="Alamat server WAHA"
            type="url"
            required={!channel}
            autoComplete="off"
            placeholder="http://192.168.1.10:3000"
            hint={channel && 'Kosongkan bila tidak diganti. Bila diganti, isi ulang API key.'}
            {...text('base_url')}
          />
          <TextField label="Sesi" required maxLength={128} {...text('session')} />
        </div>
      )}
      <TextField
        label={waha ? 'API key WAHA' : 'Token bot'}
        type="password"
        autoComplete="new-password"
        required={!waha && !channel}
        hint={keep}
        {...text('secret')}
      />
      <SelectField label="Kirim alert" value={severity} options={SEVERITIES} onChange={setSeverity} />
      <Toggle label="Cadangan, dipakai bila kanal utama gagal" checked={fallback} onChange={setFallback} />
      <Toggle label="Aktif" checked={enabled} onChange={setEnabled} />
    </FormDialog>
  )
}
