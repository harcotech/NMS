import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, CircleCheck, Pause, Pencil, Play, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { Confirm } from '@/components/confirm'
import { Pagination } from '@/components/fields'
import { Heartbeat } from '@/components/heartbeat'
import { SeriesCard } from '@/components/series-card'
import { ServiceDialog } from '@/components/service-dialog'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { CertificateBadge, ServiceBadge, SeverityBadge } from '@/components/status'
import { TimeBar } from '@/components/time-bar'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { type Alert, api, type CheckPoint, type Page, type Series, type Service } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, duration, latency, number, stamp } from '@/lib/format'
import { useNow } from '@/lib/now'
import { BUCKET_MS } from '@/lib/series'
import type { Look } from '@/lib/series-option'
import { endpoint, KIND, loss, outages, percent } from '@/lib/services'
import { useTimeRange } from '@/lib/time-range'

const LOOK: Look = { names: { rx: 'Waktu respons' }, format: latency }
const pick = (point: CheckPoint) => ({ rx: point.latency_ms, tx: null })
const LOSS: Look = { names: { rx: 'Packet loss' }, format: loss }
const pickLoss = (point: CheckPoint) => ({ rx: point.loss_percent, tx: null })
/** Netwatch jenis `simple` dan `dns` hanya melaporkan berhasil atau gagal. */
const timed = ({ probe_kind }: Service) => probe_kind === null || ['icmp', 'tcp', 'http', 'https'].includes(probe_kind)
const failed = (series: Series<CheckPoint>) => outages(series.points, BUCKET_MS[series.bucket])

export function ServicePage() {
  const { id = '' } = useParams()
  const time = useTimeRange()
  const query = useQuery({
    queryKey: ['services', id],
    queryFn: async () => (await api.get<Service>(`/services/${id}`)).data,
  })
  return (
    <>
      <Link
        to="/services"
        className="inline-flex items-center gap-1 text-sm text-muted-foreground hover:underline"
      >
        <ArrowLeft className="size-4" aria-hidden /> Semua layanan
      </Link>
      <QueryView query={query}>
        {(service) => (
          <>
            <Header service={service} />
            <Overview service={service} />
            <TimeBar time={time} />
            <SeriesCard<CheckPoint, Series<CheckPoint>>
              title={`Waktu respons ${service.name}`}
              url={`/services/${service.id}/checks`}
              queryKey={['services', service.id, 'checks']}
              pollIntervalSec={service.interval_sec}
              pick={pick}
              look={LOOK}
              outages={failed}
              time={time}
              columns={[
                { label: 'Rata-rata', value: (p) => latency(p.latency_ms) },
                { label: 'Paling lambat', value: (p) => latency(p.latency_ms_max) },
                { label: 'Uptime', value: (p) => percent(p.uptime_percent) },
                { label: 'Gagal', value: (p) => number(p.failures) },
              ]}
              empty={
                timed(service)
                  ? 'Grafik muncul setelah ada pemeriksaan yang berhasil.'
                  : 'MikroTik tidak mengukur waktu respons untuk jenis pemeriksaan ini.'
              }
            />
            {service.probe_kind === 'icmp' && (
              <SeriesCard<CheckPoint, Series<CheckPoint>>
                title={`Packet loss ${service.name}`}
                url={`/services/${service.id}/checks`}
                queryKey={['services', service.id, 'checks']}
                pollIntervalSec={service.interval_sec}
                pick={pickLoss}
                look={LOSS}
                outages={failed}
                time={time}
                columns={[
                  { label: 'Rata-rata', value: (p) => loss(p.loss_percent) },
                  { label: 'Tertinggi', value: (p) => loss(p.loss_percent_max) },
                ]}
                empty="Grafik muncul setelah ada hasil dari MikroTik."
              />
            )}
            <Incidents id={service.id} />
          </>
        )}
      </QueryView>
    </>
  )
}

function Header({ service }: { service: Service }) {
  const { admin } = usePermissions()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [dialog, setDialog] = useState<'edit' | 'delete'>()
  const pause = useMutation({
    mutationFn: () => api.patch(`/services/${service.id}`, { enabled: !service.enabled }),
    onSuccess: () =>
      Promise.all([['services'], ['summary']].map((queryKey) => client.invalidateQueries({ queryKey }))),
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/services/${service.id}`),
    onSuccess: async () => {
      await navigate('/services')
      client.removeQueries({ queryKey: ['services', service.id] })
      await client.invalidateQueries()
    },
  })
  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="text-2xl font-semibold tracking-tight wrap-anywhere">{service.name}</h1>
        <ServiceBadge service={service} />
        <CertificateBadge service={service} />
        {admin && (
          <div className="flex flex-wrap gap-2 sm:ml-auto">
            <Button variant="outline" disabled={pause.isPending} onClick={() => pause.mutate()}>
              {service.enabled ? <Pause aria-hidden /> : <Play aria-hidden />}
              {service.enabled ? 'Jeda' : 'Lanjutkan'}
            </Button>
            <Button variant="outline" onClick={() => setDialog('edit')}>
              <Pencil aria-hidden /> Ubah
            </Button>
            <Button variant="destructive" onClick={() => setDialog('delete')}>
              <Trash2 aria-hidden /> Hapus
            </Button>
          </div>
        )}
      </div>
      <InlineError error={pause.error} />
      {dialog === 'edit' && <ServiceDialog service={service} onClose={() => setDialog(undefined)} />}
      {dialog === 'delete' && (
        <Confirm
          title={`Hapus ${service.name}?`}
          action="Hapus layanan"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onClose={() => setDialog(undefined)}
        >
          Riwayat pemeriksaan dan gangguannya ikut terhapus.
        </Confirm>
      )}
    </>
  )
}

function Overview({ service }: { service: Service }) {
  return (
    <Card>
      <CardContent className="space-y-5">
        <Heartbeat beats={service.recent} slots={50} />
        {service.enabled && service.last_error && (
          <p className="text-sm wrap-anywhere text-red-700 dark:text-red-300">{service.last_error}</p>
        )}
        <dl className="grid grid-cols-2 gap-4 sm:grid-cols-4">
          <Fact label="Uptime 24 jam">{percent(service.uptime_24h)}</Fact>
          <Fact label="Uptime 7 hari">{percent(service.uptime_7d)}</Fact>
          <Fact label="Uptime 30 hari">{percent(service.uptime_30d)}</Fact>
          <Fact label="Respons terakhir">{latency(service.last_latency_ms)}</Fact>
        </dl>
        <dl className="grid gap-4 border-t pt-4 text-sm sm:grid-cols-3">
          <Detail label={KIND[service.kind]}>{endpoint(service)}</Detail>
          <Detail label="Pemeriksaan">
            {service.kind === 'netwatch' ? `Oleh ${service.device_name}` : `Tiap ${service.interval_sec} detik`}, terakhir{' '}
            {ago(service.last_checked_at)}
          </Detail>
          <Detail label="Status sejak">{stamp(service.status_since)}</Detail>
          {service.last_loss_percent != null && (
            <Detail label="Packet loss terakhir">{loss(service.last_loss_percent)}</Detail>
          )}
        </dl>
      </CardContent>
    </Card>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div>
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="text-xl font-semibold tabular-nums">{children}</dd>
    </div>
  )
}

function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="wrap-anywhere">{children}</dd>
    </div>
  )
}

const LIMIT = 10

function Incidents({ id }: { id: string }) {
  const now = useNow()
  const [offset, setOffset] = useState(0)
  const query = useQuery({
    queryKey: ['alerts', 'service', id, offset],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = { service_id: id, limit: LIMIT, offset }
      return (await api.get<Page<Alert>>('/alerts', { params })).data
    },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Riwayat gangguan</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState icon={CircleCheck} title="Belum pernah ada gangguan" />
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Tingkat</TableHead>
                      <TableHead>Gangguan</TableHead>
                      <TableHead>Mulai</TableHead>
                      <TableHead>Lama</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((alert) => (
                      <TableRow key={alert.id}>
                        <TableCell>
                          <SeverityBadge severity={alert.severity} />
                        </TableCell>
                        <TableCell className="whitespace-normal">{alert.message}</TableCell>
                        <TableCell className="tabular-nums">{stamp(alert.triggered_at)}</TableCell>
                        <TableCell className="tabular-nums">
                          {duration((alert.resolved_at ? Date.parse(alert.resolved_at) : now) - Date.parse(alert.triggered_at))}
                          {!alert.resolved_at && ' (berlangsung)'}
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
      </CardContent>
    </Card>
  )
}
