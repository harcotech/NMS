import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { MapPin, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { Confirm } from '@/components/confirm'
import { Pagination, TextField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { EmptyState, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, fieldErrors, type Page, type Pop } from '@/lib/api'

const LIMIT = 25
type Editing = { kind: 'form'; pop?: Pop } | { kind: 'delete'; pop: Pop }

export function PopsPage() {
  const client = useQueryClient()
  const [offset, setOffset] = useState(0)
  const [editing, setEditing] = useState<Editing>()
  const close = () => setEditing(undefined)
  const query = useQuery({
    queryKey: ['pops', 'list', offset],
    placeholderData: keepPreviousData,
    queryFn: async () => (await api.get<Page<Pop>>('/pops', { params: { limit: LIMIT, offset } })).data,
  })
  const remove = useMutation({
    mutationFn: (id: string) => api.delete(`/pops/${id}`),
    onSuccess: async () => {
      await client.invalidateQueries()
      close()
    },
  })
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">POP</h1>
        <Button onClick={() => setEditing({ kind: 'form' })}>
          <Plus aria-hidden /> Tambah POP
        </Button>
      </div>
      <Card className="py-0">
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState icon={MapPin} title="Belum ada POP">
                Tambahkan lokasi, lalu pilih POP-nya saat mengubah perangkat.
              </EmptyState>
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Nama</TableHead>
                      <TableHead>Kode</TableHead>
                      <TableHead>Lokasi</TableHead>
                      <TableHead className="text-right">Perangkat</TableHead>
                      <TableHead className="text-right">Tindakan</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((pop) => (
                      <TableRow key={pop.id}>
                        <TableCell className="font-medium">{pop.name}</TableCell>
                        <TableCell>{pop.code ?? '-'}</TableCell>
                        <TableCell className="whitespace-normal">{pop.location ?? '-'}</TableCell>
                        <TableCell className="text-right tabular-nums">{pop.device_count}</TableCell>
                        <TableCell className="space-x-1 text-right">
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            aria-label={`Ubah ${pop.name}`}
                            onClick={() => setEditing({ kind: 'form', pop })}
                          >
                            <Pencil aria-hidden />
                          </Button>
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            aria-label={`Hapus ${pop.name}`}
                            onClick={() => {
                              remove.reset()
                              setEditing({ kind: 'delete', pop })
                            }}
                          >
                            <Trash2 aria-hidden />
                          </Button>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
              </>
            )
          }
        </QueryView>
      </Card>
      {editing?.kind === 'form' && <PopDialog {...(editing.pop && { pop: editing.pop })} onClose={close} />}
      {editing?.kind === 'delete' && (
        <Confirm
          title={`Hapus ${editing.pop.name}?`}
          action="Hapus POP"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(editing.pop.id)}
          onClose={close}
        >
          POP yang masih berisi perangkat tidak bisa dihapus.
        </Confirm>
      )}
    </>
  )
}

function PopDialog({ pop, onClose }: { pop?: Pop; onClose: () => void }) {
  const client = useQueryClient()
  const [form, setForm] = useState({
    name: pop?.name ?? '',
    code: pop?.code ?? '',
    location: pop?.location ?? '',
    notes: pop?.notes ?? '',
  })
  const save = useMutation({
    mutationFn: () => {
      const body = {
        name: form.name.trim(),
        code: form.code.trim() || null,
        location: form.location.trim() || null,
        notes: form.notes.trim() || null,
      }
      return pop ? api.patch(`/pops/${pop.id}`, body) : api.post('/pops', body)
    },
    onSuccess: async () => {
      await client.invalidateQueries()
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
      title={pop ? `Ubah ${pop.name}` : 'Tambah POP'}
      description="POP adalah lokasi tempat switch berada."
      save={save}
      onClose={onClose}
    >
      <TextField label="Nama" required maxLength={128} placeholder="POP Pamah" {...text('name')} />
      <TextField label="Kode" maxLength={32} {...text('code')} />
      <TextField label="Lokasi" maxLength={255} {...text('location')} />
      <TextField label="Catatan" maxLength={2000} {...text('notes')} />
    </FormDialog>
  )
}
