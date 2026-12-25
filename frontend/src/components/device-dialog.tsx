import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { type ChangeEvent, type FormEvent, useState } from 'react'

import { SelectField, TextField, Toggle } from '@/components/fields'
import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { api, AUTH_PROTOCOLS, type Device, fetchAll, fieldErrors, type Pop, PRIV_PROTOCOLS } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { createPayload, type DeviceForm, initialForm, NO_POP, updatePayload } from '@/lib/device-form'

const LEVELS = [
  { value: 'authPriv', label: 'authPriv (autentikasi dan enkripsi)' },
  { value: 'authNoPriv', label: 'authNoPriv (autentikasi saja)' },
  { value: 'noAuthNoPriv', label: 'noAuthNoPriv (tanpa pengaman)' },
] as const
const VERSIONS = [
  { value: 'v2c', label: 'v2c' },
  { value: 'v3', label: 'v3' },
] as const
const AUTH_OPTIONS = AUTH_PROTOCOLS.map((value) => ({
  value,
  label: value.toUpperCase().replace(/^SHA(?=\d{3})/, 'SHA-'),
}))
const PRIV_OPTIONS = PRIV_PROTOCOLS.map((value) => ({
  value,
  label: value
    .toUpperCase()
    .replace('AES', 'AES-')
    .replace(/(\d)C$/, '$1 (Cisco)'),
}))

type TextKey = {
  [K in keyof DeviceForm]: DeviceForm[K] extends string ? (string extends DeviceForm[K] ? K : never) : never
}[keyof DeviceForm]

export function DeviceDialog({
  device,
  onClose,
}: {
  device?: Device
  onClose: () => void
}) {
  const client = useQueryClient()
  const { admin } = usePermissions()
  const [form, setForm] = useState(() => initialForm(device))
  const set = (patch: Partial<DeviceForm>) => setForm((old) => ({ ...old, ...patch }))
  const save = useMutation({
    mutationFn: async () => {
      if (device) await api.patch(`/devices/${device.id}`, updatePayload(form, device))
      else await api.post('/devices', createPayload(form))
    },
    onSuccess: async () => {
      await Promise.all(
        [['devices'], ['device'], ['summary']].map((queryKey) => client.invalidateQueries({ queryKey })),
      )
      onClose()
    },
  })
  const pops = useQuery({ queryKey: ['pops', 'all'], queryFn: () => fetchAll<Pop>('/pops') })
  const errors = fieldErrors(save.error)
  const text = (key: TextKey, errorKey: string = key) => ({
    value: form[key],
    error: errors[errorKey],
    onChange: (event: ChangeEvent<HTMLInputElement>) => set({ [key]: event.target.value }),
  })
  const submit = (event: FormEvent) => {
    event.preventDefault()
    save.mutate()
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{device ? `Ubah ${device.name}` : 'Tambah perangkat'}</DialogTitle>
          <DialogDescription>
            {device && !admin
              ? 'Alamat, port, dan kredensial hanya bisa diubah admin.'
              : 'Kredensial disimpan terenkripsi dan tidak pernah ditampilkan lagi.'}
          </DialogDescription>
        </DialogHeader>
        <form className="space-y-4" onSubmit={submit}>
          <TextField label="Nama" required maxLength={128} {...text('name')} />
          <div className="grid gap-4 sm:grid-cols-[1fr_7rem]">
            <TextField
              label="Alamat IP atau nama host"
              required
              disabled={!admin}
              {...text('hostname_or_ip')}
            />
            <TextField
              label="Port SNMP"
              type="number"
              min={1}
              max={65535}
              required
              disabled={!admin}
              {...text('snmp_port')}
            />
          </div>
          <div className="grid gap-4 sm:grid-cols-3">
            <TextField label="Vendor" maxLength={128} {...text('vendor')} />
            <TextField label="Model" maxLength={128} {...text('model')} />
            <TextField
              label="Interval (detik)"
              type="number"
              min={10}
              max={86400}
              required
              {...text('poll_interval_sec')}
            />
          </div>
          <SelectField
            label="POP"
            value={form.pop_id}
            disabled={!pops.data}
            options={[
              { value: NO_POP, label: 'Tanpa POP' },
              ...(pops.data ?? []).map((pop) => ({ value: pop.id, label: pop.name })),
            ]}
            onChange={(pop_id) => set({ pop_id })}
          />
          <InlineError error={pops.error} />
          <Toggle label="Pantau perangkat ini" checked={form.enabled} onChange={(enabled) => set({ enabled })} />
          {device && admin && (
            <Toggle
              label="Ganti kredensial SNMP"
              checked={form.replaceSnmp}
              onChange={(replaceSnmp) => set({ replaceSnmp })}
            />
          )}
          {admin && form.replaceSnmp && (
            <fieldset className="space-y-4 rounded-lg border p-3">
              <legend className="px-1 text-sm font-medium">Kredensial SNMP</legend>
              <SelectField
                label="Versi"
                value={form.version}
                options={VERSIONS}
                onChange={(version) => set({ version })}
              />
              {form.version === 'v2c' ? (
                <TextField
                  label="Community"
                  type="password"
                  autoComplete="off"
                  required
                  {...text('community', 'snmp.community')}
                />
              ) : (
                <V3Fields form={form} set={set} text={text} />
              )}
            </fieldset>
          )}
          {save.isError && Object.keys(errors).length === 0 && <InlineError error={save.error} />}
          {errors.body && <p role="alert" className="text-sm text-destructive">{errors.body}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Batal
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? 'Menyimpan...' : 'Simpan'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function V3Fields({
  form,
  set,
  text,
}: {
  form: DeviceForm
  set: (patch: Partial<DeviceForm>) => void
  text: (
    key: TextKey,
    errorKey?: string,
  ) => {
    value: string
    error: string | undefined
    onChange: (event: ChangeEvent<HTMLInputElement>) => void
  }
}) {
  const secret = { type: 'password', autoComplete: 'off', minLength: 8, required: true } as const
  return (
    <>
      <TextField
        label="Username SNMP"
        autoComplete="off"
        required
        maxLength={32}
        {...text('username', 'snmp.username')}
      />
      <SelectField
        label="Tingkat keamanan"
        value={form.level}
        options={LEVELS}
        onChange={(level) => set({ level })}
      />
      {form.level !== 'noAuthNoPriv' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <SelectField
            label="Protokol autentikasi"
            value={form.authProtocol}
            options={AUTH_OPTIONS}
            onChange={(authProtocol) => set({ authProtocol })}
          />
          <TextField
            label="Password autentikasi"
            {...secret}
            {...text('authPassword', 'snmp.auth.password')}
          />
        </div>
      )}
      {form.level === 'authPriv' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <SelectField
            label="Protokol privacy"
            value={form.privProtocol}
            options={PRIV_OPTIONS}
            onChange={(privProtocol) => set({ privProtocol })}
          />
          <TextField
            label="Password privacy"
            {...secret}
            {...text('privPassword', 'snmp.privacy.password')}
          />
        </div>
      )}
    </>
  )
}
