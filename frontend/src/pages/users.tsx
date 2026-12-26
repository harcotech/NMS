import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { type FormEvent, useId, useState } from 'react'

import { Confirm } from '@/components/confirm'
import { Pagination, SelectField, TextField } from '@/components/fields'
import { InlineError, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, fieldErrors, type Page, type Role, type User } from '@/lib/api'
import { dateTime } from '@/lib/format'

const LIMIT = 25
const ROLES: { value: Role; label: string }[] = [
  { value: 'technician', label: 'Teknisi (hanya dashboard)' },
  { value: 'viewer', label: 'Viewer (melihat semua menu)' },
  { value: 'operator', label: 'Operator (kelola pemantauan dan alert)' },
  { value: 'admin', label: 'Admin (akses penuh)' },
]

type Editing = { kind: 'form'; user?: User } | { kind: 'delete'; user: User }

export function UsersPage() {
  const client = useQueryClient()
  const [offset, setOffset] = useState(0)
  const [editing, setEditing] = useState<Editing>()
  const close = () => setEditing(undefined)
  const query = useQuery({
    queryKey: ['users', offset],
    placeholderData: keepPreviousData,
    queryFn: async () =>
      (await api.get<Page<User>>('/users', { params: { limit: LIMIT, offset } })).data,
  })
  const remove = useMutation({
    mutationFn: (id: string) => api.delete(`/users/${id}`),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['users'] })
      close()
    },
  })
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Pengguna</h1>
        <Button onClick={() => setEditing({ kind: 'form' })}>
          <Plus aria-hidden /> Tambah pengguna
        </Button>
      </div>
      <Card className="py-0">
        <QueryView query={query}>
          {({ items, total }) => (
            <>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Username</TableHead>
                    <TableHead>Email</TableHead>
                    <TableHead>Role</TableHead>
                    <TableHead>Status</TableHead>
                    <TableHead>Dibuat</TableHead>
                    <TableHead className="text-right">Tindakan</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {items.map((user) => (
                    <TableRow key={user.id}>
                      <TableCell className="font-medium">{user.username}</TableCell>
                      <TableCell>{user.email}</TableCell>
                      <TableCell>{user.role}</TableCell>
                      <TableCell>{user.is_active ? 'Aktif' : 'Nonaktif'}</TableCell>
                      <TableCell>{dateTime(user.created_at)}</TableCell>
                      <TableCell className="space-x-1 text-right">
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          aria-label={`Ubah ${user.username}`}
                          onClick={() => setEditing({ kind: 'form', user })}
                        >
                          <Pencil aria-hidden />
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          aria-label={`Hapus ${user.username}`}
                          onClick={() => {
                            remove.reset()
                            setEditing({ kind: 'delete', user })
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
          )}
        </QueryView>
      </Card>
      {editing?.kind === 'form' && <UserDialog user={editing.user} onClose={close} />}
      {editing?.kind === 'delete' && (
        <Confirm
          title={`Hapus ${editing.user.username}?`}
          action="Hapus pengguna"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(editing.user.id)}
          onClose={close}
        >
          Akun ini langsung kehilangan akses dan tidak bisa dikembalikan.
        </Confirm>
      )}
    </>
  )
}

function UserDialog({ user, onClose }: { user: User | undefined; onClose: () => void }) {
  const client = useQueryClient()
  const activeId = useId()
  const [username, setUsername] = useState('')
  const [email, setEmail] = useState(user?.email ?? '')
  const [password, setPassword] = useState('')
  const [role, setRole] = useState<Role>(user?.role ?? 'viewer')
  const [active, setActive] = useState(user?.is_active ?? true)
  const save = useMutation({
    mutationFn: async () => {
      if (!user) {
        await api.post('/users', { username, email, role, password })
        return
      }
      const changes = { email, role, is_active: active, ...(password && { password }) }
      await api.patch(`/users/${user.id}`, changes)
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['users'] })
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  const submit = (event: FormEvent) => {
    event.preventDefault()
    save.mutate()
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{user ? `Ubah ${user.username}` : 'Tambah pengguna'}</DialogTitle>
          <DialogDescription>
            Mengganti password atau menonaktifkan akun mengakhiri semua sesi pengguna itu.
          </DialogDescription>
        </DialogHeader>
        <form className="space-y-4" onSubmit={submit}>
          {!user && (
            <TextField
              label="Username"
              required
              minLength={3}
              maxLength={64}
              autoComplete="off"
              value={username}
              error={errors.username}
              onChange={(e) => setUsername(e.target.value)}
            />
          )}
          <TextField
            label="Email"
            type="email"
            required
            value={email}
            error={errors.email}
            onChange={(e) => setEmail(e.target.value)}
          />
          <TextField
            label={user ? 'Password baru' : 'Password'}
            type="password"
            autoComplete="new-password"
            required={!user}
            minLength={12}
            maxLength={128}
            value={password}
            error={errors.password}
            hint={user ? 'Kosongkan bila tidak diganti. Minimal 12 karakter.' : 'Minimal 12 karakter.'}
            onChange={(e) => setPassword(e.target.value)}
          />
          <SelectField label="Role" value={role} options={ROLES} onChange={setRole} />
          {user && (
            <div className="flex items-center gap-2">
              <Switch id={activeId} checked={active} onCheckedChange={setActive} />
              <Label htmlFor={activeId}>Akun aktif</Label>
            </div>
          )}
          {save.isError && Object.keys(errors).length === 0 && <InlineError error={save.error} />}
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
