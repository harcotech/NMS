import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CircleCheck } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { Pagination, SelectField } from '@/components/fields'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { SeverityBadge } from '@/components/status'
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
import { type Alert, type AlertStatus, api, type Page, type Severity } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ALERT_STATUS, dateTime } from '@/lib/format'

const LIMIT = 25
type StatusFilter = AlertStatus | 'active' | 'all'

const STATUSES: { value: StatusFilter; label: string }[] = [
  { value: 'active', label: 'Aktif' },
  { value: 'open', label: ALERT_STATUS.open },
  { value: 'acknowledged', label: ALERT_STATUS.acknowledged },
  { value: 'resolved', label: ALERT_STATUS.resolved },
  { value: 'all', label: 'Semua status' },
]
const SEVERITIES: { value: Severity | 'all'; label: string }[] = [
  { value: 'all', label: 'Semua tingkat' },
  { value: 'critical', label: 'Kritis' },
  { value: 'warning', label: 'Peringatan' },
  { value: 'info', label: 'Info' },
]

export function AlertsPage() {
  const { operate } = usePermissions()
  const client = useQueryClient()
  const [status, setStatus] = useState<StatusFilter>('active')
  const [severity, setSeverity] = useState<Severity | 'all'>('all')
  const [offset, setOffset] = useState(0)
  const query = useQuery({
    queryKey: ['alerts', status, severity, offset],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = {
        limit: LIMIT,
        offset,
        ...(status !== 'all' && { status }),
        ...(severity !== 'all' && { severity }),
      }
      return (await api.get<Page<Alert>>('/alerts', { params })).data
    },
  })
  const change = useMutation({
    mutationFn: ({ id, action }: { id: string; action: 'acknowledge' | 'resolve' }) =>
      api.post(`/alerts/${id}/${action}`),
    onSettled: () =>
      Promise.all(
        [['alerts'], ['summary']].map((queryKey) => client.invalidateQueries({ queryKey })),
      ),
  })

  return (
    <>
      <h1 className="text-2xl font-semibold tracking-tight">Alert</h1>
      <div className="flex flex-wrap gap-2">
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
        <SelectField
          label="Tingkat"
          hideLabel
          value={severity}
          options={SEVERITIES}
          onChange={(next) => {
            setSeverity(next)
            setOffset(0)
          }}
        />
      </div>
      <InlineError error={change.error} />
      <Card className="py-0">
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState
                icon={status === 'active' ? CircleCheck : undefined}
                title={status === 'active' ? 'Tidak ada alert aktif' : 'Tidak ada alert yang cocok'}
              />
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Tingkat</TableHead>
                      <TableHead>Alert</TableHead>
                      <TableHead>Mulai</TableHead>
                      <TableHead>Status</TableHead>
                      {operate && <TableHead className="text-right">Tindakan</TableHead>}
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((alert) => (
                      <TableRow key={alert.id}>
                        <TableCell>
                          <SeverityBadge severity={alert.severity} />
                        </TableCell>
                        <TableCell className="whitespace-normal">
                          <Link to={`/devices/${alert.device_id}`} className="hover:underline">
                            {alert.message}
                          </Link>
                        </TableCell>
                        <TableCell>{dateTime(alert.triggered_at)}</TableCell>
                        <TableCell>
                          {ALERT_STATUS[alert.status]}
                          <span className="block text-xs text-muted-foreground">
                            {alert.status === 'resolved'
                              ? dateTime(alert.resolved_at)
                              : alert.acknowledged_by && `oleh ${alert.acknowledged_by}`}
                          </span>
                        </TableCell>
                        {operate && (
                          <TableCell className="space-x-2 text-right">
                            {alert.status === 'open' && (
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={change.isPending}
                                onClick={() => change.mutate({ id: alert.id, action: 'acknowledge' })}
                              >
                                Akui
                              </Button>
                            )}
                            {alert.status !== 'resolved' && (
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={change.isPending}
                                onClick={() => change.mutate({ id: alert.id, action: 'resolve' })}
                              >
                                Selesaikan
                              </Button>
                            )}
                          </TableCell>
                        )}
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
    </>
  )
}
