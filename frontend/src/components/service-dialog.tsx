import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { SelectField, TextField, Toggle } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { api, fieldErrors, type Service, type ServiceKind } from '@/lib/api'
import { KIND } from '@/lib/services'

const KINDS = (['http', 'tcp', 'ping'] as const).map((value) => ({ value, label: KIND[value] }))

const TARGET: Record<Exclude<ServiceKind, 'netwatch'>, { label: string; placeholder: string }> = {
  http: { label: 'Alamat (URL)', placeholder: 'https://contoh.id' },
  tcp: { label: 'Host atau alamat IP', placeholder: '10.0.0.1' },
  ping: { label: 'Host atau alamat IP', placeholder: '10.0.0.1' },
}

export function ServiceDialog({ service, onClose }: { service?: Service; onClose: () => void }) {
  const client = useQueryClient()
  const [kind, setKind] = useState<ServiceKind>(service?.kind ?? 'http')
  const [form, setForm] = useState({
    name: service?.name ?? '',
    target: service?.target ?? '',
    port: service?.port?.toString() ?? '',
    keyword: service?.keyword ?? '',
    expected_status: service?.expected_status?.toString() ?? '',
    interval_sec: (service?.interval_sec ?? 60).toString(),
    timeout_sec: (service?.timeout_sec ?? 10).toString(),
    retries: (service?.retries ?? 1).toString(),
  })
  const [ignoreTls, setIgnoreTls] = useState(service?.ignore_tls ?? false)
  const [enabled, setEnabled] = useState(service?.enabled ?? true)
  // Cara memeriksanya diatur di MikroTik.
  const remote = kind === 'netwatch'
  const save = useMutation({
    mutationFn: async () => {
      if (service && remote) return api.patch(`/services/${service.id}`, { name: form.name.trim(), enabled })
      const web = kind === 'http'
      const body = {
        name: form.name.trim(),
        target: form.target.trim(),
        port: kind === 'tcp' ? Number(form.port) : null,
        keyword: (web && form.keyword) || null,
        expected_status: web && form.expected_status ? Number(form.expected_status) : null,
        ignore_tls: web && ignoreTls,
        interval_sec: Number(form.interval_sec),
        timeout_sec: Number(form.timeout_sec),
        retries: Number(form.retries),
        enabled,
      }
      return (service
        ? api.patch(`/services/${service.id}`, body)
        : api.post('/services', { ...body, kind }))
    },
    onSuccess: async () => {
      await Promise.all(
        [['services'], ['summary'], ['alerts']].map((queryKey) => client.invalidateQueries({ queryKey })),
      )
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const text = (key: keyof typeof form) => ({
    value: form[key],
    error: errors[key],
    onChange: (e: { target: { value: string } }) => setForm({ ...form, [key]: e.target.value }),
  })
  const count = (key: keyof typeof form, min: number, max: number) => ({
    ...text(key),
    type: 'number',
    required: true,
    min,
    max,
  })
  return (
    <FormDialog
      title={service ? `Ubah ${service.name}` : 'Tambah layanan'}
      description={
        remote
          ? 'Tujuan, interval, dan batasnya diatur di Netwatch MikroTik.'
          : 'Layanan diperiksa berkala langsung dari server NMS.'
      }
      save={save}
      onClose={onClose}
    >
      {kind !== 'netwatch' && (
        <SelectField label="Jenis" value={kind} options={KINDS} disabled={Boolean(service)} onChange={setKind} />
      )}
      <TextField label="Nama" required maxLength={128} placeholder="Website utama" {...text('name')} />
      {kind !== 'netwatch' && (
        <>
          <div className={kind === 'tcp' ? 'grid gap-4 sm:grid-cols-[1fr_7rem]' : undefined}>
            <TextField required maxLength={2048} {...TARGET[kind]} {...text('target')} />
            {kind === 'tcp' && <TextField label="Port" placeholder="443" {...count('port', 1, 65535)} />}
          </div>
          {kind === 'http' && (
            <>
              <TextField
                label="Teks yang harus ada di halaman"
                maxLength={255}
                hint="Opsional. Huruf besar dan kecil dibedakan."
                {...text('keyword')}
              />
              <TextField
                label="Kode HTTP yang diharapkan"
                type="number"
                min={200}
                max={599}
                hint="Kosongkan untuk menerima 200 sampai 299."
                {...text('expected_status')}
              />
              <Toggle label="Abaikan masalah sertifikat HTTPS" checked={ignoreTls} onChange={setIgnoreTls} />
            </>
          )}
          <div className="grid items-start gap-4 sm:grid-cols-3">
            <TextField label="Interval (detik)" {...count('interval_sec', 20, 86400)} />
            <TextField label="Batas waktu (detik)" {...count('timeout_sec', 1, 60)} />
            <TextField label="Cek ulang" {...count('retries', 0, 5)} />
          </div>
          <p className="text-xs text-muted-foreground">
            Bila gagal, layanan dicek ulang sebanyak ini dengan jeda 3 detik sebelum dinyatakan down.
          </p>
        </>
      )}
      <Toggle label="Pantau layanan ini" checked={enabled} onChange={setEnabled} />
    </FormDialog>
  )
}
