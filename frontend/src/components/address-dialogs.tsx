import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useId, useState } from 'react'

import { SelectField, TextField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { InlineError } from '@/components/states'
import { api, fetchAll, fieldErrors, type IpAddress, type IpNetwork, type Pop } from '@/lib/api'

const NO_POP = 'none'
const KINDS = ['Router', 'Switch', 'OLT', 'Access point', 'CCTV', 'Server', 'Komputer', 'Printer']

/** `item` kosong atau belum tercatat: catatan baru. Nama perangkat yang dipantau diatur di menu Perangkat. */
export function AddressDialog({
  address,
  item,
  onClose,
}: {
  address: string
  item?: IpAddress | undefined
  onClose: () => void
}) {
  const client = useQueryClient()
  const list = useId()
  const monitored = item?.state === 'monitored'
  const pops = useQuery({
    queryKey: ['pops', 'all'],
    queryFn: () => fetchAll<Pop>('/pops'),
    enabled: !monitored,
  })
  const [form, setForm] = useState({
    address,
    name: item?.name ?? '',
    kind: item?.kind ?? '',
    pop_id: item?.pop_id ?? NO_POP,
    notes: item?.notes ?? '',
  })
  const save = useMutation({
    mutationFn: async () => {
      const notes = form.notes.trim() || null
      const record = item?.record_id && `/ip-addresses/${item.record_id}`
      if (monitored && !notes) {
        // Catatan kosong tidak disimpan, supaya jaringannya tetap bisa dihapus.
        if (record) await api.delete(record)
        return
      }
      const body: Record<string, string | null> = monitored
        ? { notes }
        : {
            name: form.name.trim(),
            kind: form.kind.trim() || null,
            pop_id: form.pop_id === NO_POP ? null : form.pop_id,
            notes,
          }
      if (record) await api.patch(record, body)
      else await api.post('/ip-addresses', { ...body, address: form.address.trim() })
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['ip'] })
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const text = (key: keyof typeof form) => ({
    value: form[key],
    error: errors[key],
    onChange: (e: { target: { value: string } }) => setForm({ ...form, [key]: e.target.value }),
  })
  const notes = (
    <TextField
      label="Catatan"
      maxLength={2000}
      hint="Jangan tulis password di sini: operator juga bisa membacanya."
      {...text('notes')}
    />
  )
  if (monitored) {
    return (
      <FormDialog
        title={`Catatan ${item.name}`}
        description={`${address}. Nama dan lokasinya diatur di menu Perangkat.`}
        save={save}
        onClose={onClose}
      >
        {notes}
        {errors.address && <InlineError error={save.error} />}
      </FormDialog>
    )
  }
  return (
    <FormDialog
      title={item?.record_id ? `Ubah ${item.name}` : 'Catat perangkat'}
      description="Untuk perangkat yang tidak dipantau NMS, misalnya CCTV atau access point."
      save={save}
      onClose={onClose}
    >
      <TextField
        label="Alamat IP"
        required
        disabled={Boolean(item?.record_id)}
        placeholder="192.168.10.5"
        {...text('address')}
      />
      <TextField label="Nama" required maxLength={128} placeholder="CCTV pintu depan" {...text('name')} />
      <TextField label="Jenis" maxLength={64} list={list} placeholder="Pilih atau tulis sendiri" {...text('kind')} />
      <datalist id={list}>
        {KINDS.map((kind) => (
          <option key={kind} value={kind} />
        ))}
      </datalist>
      <SelectField
        label="Lokasi"
        value={form.pop_id}
        disabled={!pops.data}
        options={[
          { value: NO_POP, label: 'Tanpa POP' },
          ...(pops.data ?? []).map((pop) => ({ value: pop.id, label: pop.name })),
        ]}
        onChange={(pop_id) => setForm({ ...form, pop_id })}
      />
      <InlineError error={pops.error} />
      {notes}
    </FormDialog>
  )
}

export function NetworkDialog({
  network,
  onSaved,
  onClose,
}: {
  network?: IpNetwork | undefined
  onSaved: (network: IpNetwork) => void
  onClose: () => void
}) {
  const client = useQueryClient()
  const [form, setForm] = useState({
    cidr: network?.cidr ?? '',
    name: network?.name ?? '',
    notes: network?.notes ?? '',
  })
  const save = useMutation({
    mutationFn: async () => {
      const body = { name: form.name.trim(), notes: form.notes.trim() || null }
      const { data } = network
        ? await api.patch<IpNetwork>(`/ip-networks/${network.id}`, body)
        : await api.post<IpNetwork>('/ip-networks', { ...body, cidr: form.cidr.trim() })
      return data
    },
    onSuccess: async (saved) => {
      await client.invalidateQueries({ queryKey: ['ip'] })
      onSaved(saved)
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const text = (key: keyof typeof form) => ({
    value: form[key],
    error: errors[key],
    onChange: (e: { target: { value: string } }) => setForm({ ...form, [key]: e.target.value }),
  })
  return (
    <FormDialog
      title={network ? `Ubah ${network.name}` : 'Tambah jaringan'}
      description="Perangkat yang dipantau NMS langsung terisi. IP lain yang aktif menyusul dalam beberapa menit."
      save={save}
      onClose={onClose}
    >
      <TextField
        label="Jaringan"
        required
        disabled={Boolean(network)}
        placeholder="192.168.10.0/24"
        hint={network ? undefined : 'Dari /24 sampai /30.'}
        {...text('cidr')}
      />
      <TextField label="Nama" required maxLength={128} placeholder="Manajemen VLAN 10" {...text('name')} />
      <TextField label="Catatan" maxLength={2000} {...text('notes')} />
    </FormDialog>
  )
}
