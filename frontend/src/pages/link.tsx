import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, ArrowLeftRight, Pencil, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { Confirm } from '@/components/confirm'
import { LinkDialog } from '@/components/link-dialog'
import { LinkSideView } from '@/components/link-side'
import { MaintenanceButton } from '@/components/maintenance'
import { LinkOtdr } from '@/components/otdr'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { MaintenanceBadge, PathBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type CursorPage, type LinkEvent, type NetworkLink } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { duration, stamp } from '@/lib/format'
import { withDuration } from '@/lib/links'
import { useNow } from '@/lib/now'
import { Since } from '@/pages/links'

const SIDE: Record<string, string> = { up: 'Up', down: 'Down', unreachable: 'Tidak terjangkau' }
const SOURCE: Record<string, string> = { trap: 'Trap', syslog: 'Syslog', polling: 'Polling' }

export function LinkPage() {
  const { id = '' } = useParams()
  const { operate } = usePermissions()
  const query = useQuery({
    queryKey: ['links', id],
    queryFn: async () => (await api.get<NetworkLink>(`/links/${id}`)).data,
  })
  return (
    <>
      <Link
        to="/links"
        className="inline-flex items-center gap-1 text-sm text-muted-foreground hover:underline"
      >
        <ArrowLeft className="size-4" aria-hidden /> Semua jalur
      </Link>
      <QueryView query={query}>
        {(link) => (
          <>
            <Header link={link} />
            <Card>
              <CardContent className="grid items-center gap-4 sm:grid-cols-[1fr_auto_1fr]">
                <LinkSideView side={link.a} />
                <ArrowLeftRight className="size-5 text-muted-foreground" aria-hidden />
                <LinkSideView side={link.b} />
              </CardContent>
            </Card>
            {operate && (link.a.otdr_allowed || link.b.otdr_allowed || link.a.otdr_until || link.b.otdr_until) && (
              <Card>
                <CardHeader>
                  <CardTitle>
                    <h2>Ukur dengan OTDR</h2>
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  <LinkOtdr link={link} />
                </CardContent>
              </Card>
            )}
            <History id={link.id} />
          </>
        )}
      </QueryView>
    </>
  )
}

function Header({ link }: { link: NetworkLink }) {
  const { admin, operate } = usePermissions()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [dialog, setDialog] = useState<'edit' | 'delete'>()
  const remove = useMutation({
    mutationFn: () => api.delete(`/links/${link.id}`),
    onSuccess: async () => {
      await navigate('/links')
      client.removeQueries({ queryKey: ['links', link.id] })
      await client.invalidateQueries()
    },
  })
  return (
    <div className="flex flex-wrap items-center gap-3">
      <h1 className="text-2xl font-semibold tracking-tight">{link.name}</h1>
      <PathBadge status={link.status} enabled={link.enabled} />
      {link.maintenance_until && <MaintenanceBadge until={link.maintenance_until} />}
      {link.enabled && <Since link={link} />}
      <div className="flex flex-wrap gap-2 sm:ml-auto">
        {operate && (
          <MaintenanceButton path={`/links/${link.id}`} name={link.name} until={link.maintenance_until} />
        )}
        {admin && (
          <>
            <Button variant="outline" onClick={() => setDialog('edit')}>
              <Pencil aria-hidden /> Ubah
            </Button>
            <Button variant="destructive" onClick={() => setDialog('delete')}>
              <Trash2 aria-hidden /> Hapus
            </Button>
          </>
        )}
      </div>
      {dialog === 'edit' && <LinkDialog link={link} onClose={() => setDialog(undefined)} />}
      {dialog === 'delete' && (
        <Confirm
          title={`Hapus ${link.name}?`}
          action="Hapus jalur"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onClose={() => setDialog(undefined)}
        >
          Riwayat gangguan jalur ini ikut terhapus. Kedua switch tetap dipantau.
        </Confirm>
      )}
    </div>
  )
}

function History({ id }: { id: string }) {
  const now = useNow()
  const query = useInfiniteQuery({
    queryKey: ['links', id, 'events'],
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page: CursorPage<LinkEvent>) => page.next_cursor ?? undefined,
    queryFn: async ({ pageParam }) => {
      const params = { limit: 50, ...(pageParam && { cursor: pageParam }) }
      return (await api.get<CursorPage<LinkEvent>>(`/links/${id}/events`, { params })).data
    },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Riwayat status</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>
          {({ pages }) => {
            const events = withDuration(pages.flatMap((page) => page.items), now)
            if (events.length === 0) return <EmptyState title="Belum ada perubahan status" />
            return (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Mulai</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Lama</TableHead>
                      <TableHead>Sisi A</TableHead>
                      <TableHead>Sisi B</TableHead>
                      <TableHead>Diketahui dari</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody className="tabular-nums">
                    {events.map((event) => (
                      <TableRow key={event.id}>
                        <TableCell>{stamp(event.at)}</TableCell>
                        <TableCell>
                          <PathBadge status={event.status} />
                        </TableCell>
                        <TableCell>
                          {duration(event.ms)}
                          {event.ongoing && ' (berlangsung)'}
                        </TableCell>
                        <TableCell>{SIDE[event.a_state] ?? event.a_state}</TableCell>
                        <TableCell>{SIDE[event.b_state] ?? event.b_state}</TableCell>
                        <TableCell>{SOURCE[event.source] ?? event.source}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                {query.hasNextPage && (
                  <Button
                    className="mt-3"
                    variant="outline"
                    disabled={query.isFetchingNextPage}
                    onClick={() => void query.fetchNextPage()}
                  >
                    Muat yang lebih lama
                  </Button>
                )}
                <InlineError error={query.isFetchNextPageError && query.error} />
              </>
            )
          }}
        </QueryView>
      </CardContent>
    </Card>
  )
}
