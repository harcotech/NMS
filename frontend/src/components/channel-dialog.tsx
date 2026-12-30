import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { SelectField, TextField, Toggle } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { SirenFields } from '@/components/siren-fields'
import { api, type Channel, fieldErrors, type Severity, type Siren } from '@/lib/api'

const PROVIDERS = [
  { value: 'waha', label: 'WhatsApp (WAHA)' },
  { value: 'telegram', label: 'Telegram' },
  { value: 'shelly', label: 'Sirine (relay Shelly)' },
] as const
const NEW_SIREN: Siren = {
  output: 0,
  seconds: 30,
  triggers: ['link_down', 'device_down', 'service_down'],
  quiet_from: null,
  quiet_to: null,
}
const TARGET: Record<Channel['provider'], { label: string; hint?: string; placeholder?: string }> = {
  waha: { label: 'ID grup atau nomor WhatsApp', hint: 'Grup berakhiran @g.us' },
  telegram: { label: 'Chat ID Telegram' },
  shelly: {
    label: 'Alamat relay',
    hint: 'Alamat lokal, tanpa http://. Lewat VPN MikroTik, izinkan dulu port 80 ke alamat ini di router.',
    placeholder: '192.168.10.50',
  },
}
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
  const [siren, setSiren] = useState(channel?.siren ?? NEW_SIREN)
  const [form, setForm] = useState({
    name: channel?.name ?? '',
    target: channel?.target ?? '',
    session: channel?.session ?? 'default',
    base_url: '',
    secret: '',
  })
  const waha = provider === 'waha'
  const shelly = provider === 'shelly'
  const save = useMutation({
    mutationFn: async () => {
      const body = {
        name: form.name.trim(),
        target: form.target.trim(),
        enabled,
        ...(shelly
          ? { siren }
          : {
              min_severity: severity,
              is_fallback: fallback,
              // Yang kosong tidak dikirim, jadi nilai lama tetap dipakai.
              ...(waha && { session: form.session.trim() }),
              ...(waha && form.base_url && { base_url: form.base_url.trim() }),
              ...(form.secret && { secret: form.secret }),
            }),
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
      description={
        shelly
          ? 'Relay menyalakan sirine saat ada gangguan, lalu mematikannya sendiri.'
          : 'Alamat dan token disimpan terenkripsi dan tidak pernah ditampilkan lagi.'
      }
      save={save}
      ready={!shelly || siren.triggers.length > 0}
      onClose={onClose}
    >
      <SelectField
        label="Layanan"
        value={provider}
        options={PROVIDERS}
        disabled={!!channel}
        onChange={setProvider}
      />
      <TextField label="Nama" required maxLength={128} placeholder={shelly ? 'Sirine NOC' : 'Grup NOC'} {...text('name')} />
      <TextField {...TARGET[provider]} required maxLength={128} {...text('target')} />
      {shelly && <SirenFields value={siren} errors={errors} onChange={setSiren} />}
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
      {!shelly && (
        <>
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
        </>
      )}
      <Toggle label="Aktif" checked={enabled} onChange={setEnabled} />
    </FormDialog>
  )
}
