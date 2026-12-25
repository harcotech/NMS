import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Cable, Plus } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { Pagination, SelectField } from '@/components/fields'
import { LinkDialog } from '@/components/link-dialog'
import { LinkSideView } from '@/components/link-side'
import { EmptyState, QueryView } from '@/components/states'
import { MaintenanceBadge, PathBadge } from '@/components/status'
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
import { api, type NetworkLink, type Page } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { duration, stamp } from '@/lib/format'
import { useNow } from '@/lib/now'

const LIMIT = 25
const STATUSES: { value: NetworkLink['status'] | 'all'; label: string }[] = [
  { value: 'all', label: 'Semua status' },
  { value: 'down', label: 'Down' },
  { value: 'degraded', label: 'Satu sisi down' },
  { value: 'up', label: 'Up' },
  { value: 'unknown', label: 'Belum diketahui' },
]

export function LinksPage() {
  const { admin } = usePermissions()
  const [status, setStatus] = useState<NetworkLink['status'] | 'all'>('all')
  const [offset, setOffset] = useState(0)
  const [adding, setAdding] = useState(false)
  const query = useQuery({
    queryKey: ['links', 'list', status, offset],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = { limit: LIMIT, offset, ...(status !== 'all' && { status }) }
      return (await api.get<Page<NetworkLink>>('/links', { params })).data
    },
  })
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Jalur antar-POP</h1>
        {admin && (
          <Button onClick={() => setAdding(true)}>
            <Plus aria-hidden /> Tambah jalur
          </Button>
        )}
      </div>
      <SelectField
        label="Status"
        hideLabel
        value={status}
        options={STATUSES}
        onChange={(next) => {
          setStatus(next)
          setOffset(0)
        }}
      />
      <Card className="py-0">
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState
                icon={Cable}
                title={status === 'all' ? 'Belum ada jalur' : 'Tidak ada jalur yang cocok'}
              >
                {status === 'all' && 'Pasangkan port di dua switch, misalnya POP Pamah ke POP Mahadir.'}
              </EmptyState>
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Jalur</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Sisi A</TableHead>
                      <TableHead>Sisi B</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((link) => (
                      <TableRow key={link.id}>
                        <TableCell className="whitespace-normal">
                          <Link to={`/links/${link.id}`} className="font-medium hover:underline">
                            {link.name}
                          </Link>
                        </TableCell>
                        <TableCell className="space-y-1">
                          <PathBadge status={link.status} enabled={link.enabled} />
                          {link.enabled && <Since link={link} />}
                          {link.maintenance_until && (
                            <div>
                              <MaintenanceBadge until={link.maintenance_until} />
                            </div>
                          )}
                        </TableCell>
                        <TableCell>
                          <LinkSideView side={link.a} />
                        </TableCell>
                        <TableCell>
                          <LinkSideView side={link.b} />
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
      {adding && <LinkDialog onClose={() => setAdding(false)} />}
    </>
  )
}

/** Awal gangguan bila sedang bermasalah, selain itu perubahan terakhir. */
export function Since({ link }: { link: Pick<NetworkLink, 'down_since' | 'last_state_change_at'> }) {
  const now = useNow()
  const at = link.down_since ?? link.last_state_change_at
  if (!at) return null
  return (
    <p className="text-xs text-muted-foreground tabular-nums">
      sejak {stamp(at)}
      <span className="block">{duration(now - Date.parse(at))}</span>
    </p>
  )
}
