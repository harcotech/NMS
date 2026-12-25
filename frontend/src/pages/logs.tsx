import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { Pause, Play, ScrollText } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import { Link } from 'react-router'

import { SelectField } from '@/components/fields'
import { ALL, PopFilter } from '@/components/pop-filter'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { BAD, PLAIN, WARN } from '@/components/status'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { api, type Device, type DeviceLog, fetchAll, type LogPage } from '@/lib/api'
import { useDebounced } from '@/lib/debounce'
import { stamp } from '@/lib/format'
import { useLogTopic } from '@/lib/live'

const LIMIT = 100
/** Dianggap masih mengikuti log terbaru bila sejauh ini dari bawah. */
const BOTTOM_PX = 40
/** Tingkat syslog, RFC 5424. */
const LEVELS = ['Darurat', 'Siaga', 'Kritis', 'Error', 'Peringatan', 'Pemberitahuan', 'Info', 'Debug']
const SEVERITIES = [
  { value: ALL, label: 'Semua tingkat' },
  { value: '3', label: 'Error dan lebih gawat' },
  { value: '4', label: 'Peringatan dan lebih gawat' },
  { value: '5', label: 'Pemberitahuan dan lebih gawat' },
  { value: '6', label: 'Info dan lebih gawat' },
]
const RANGES = [
  { value: '1', label: '1 jam terakhir' },
  { value: '24', label: '24 jam terakhir' },
  { value: '168', label: '7 hari terakhir' },
  { value: '720', label: '30 hari terakhir' },
]

export function LogsPage() {
  const [search, setSearch] = useState('')
  const [pop, setPop] = useState(ALL)
  const [device, setDevice] = useState(ALL)
  const [severity, setSeverity] = useState(ALL)
  const [hours, setHours] = useState('24')
  const term = useDebounced(search.trim(), 500)
  const devices = useQuery({ queryKey: ['devices', 'all'], queryFn: () => fetchAll<Device>('/devices') })
  const choices = (devices.data ?? []).filter((d) => pop === ALL || d.pop_id === pop)
  const filter = {
    ...(term.length >= 3 && { q: term }),
    ...(pop !== ALL && { pop_id: pop }),
    ...(device !== ALL && { device_id: device }),
    ...(severity !== ALL && { severity }),
  }
  return (
    <>
      <h1 className="text-2xl font-semibold tracking-tight">Log perangkat</h1>
      <div className="flex flex-wrap items-center gap-2">
        <Input
          type="search"
          aria-label="Cari isi log"
          placeholder="Cari isi log"
          className="max-w-64 bg-background"
          maxLength={200}
          value={search}
          onChange={(event) => setSearch(event.target.value)}
        />
        <PopFilter
          value={pop}
          onChange={(next) => {
            setPop(next)
            setDevice(ALL)
          }}
        />
        <SelectField
          label="Perangkat"
          hideLabel
          value={device}
          options={[
            { value: ALL, label: 'Semua perangkat' },
            ...choices.map((d) => ({ value: d.id, label: d.name })),
          ]}
          onChange={setDevice}
        />
        <SelectField label="Tingkat" hideLabel value={severity} options={SEVERITIES} onChange={setSeverity} />
        <SelectField label="Waktu" hideLabel value={hours} options={RANGES} onChange={setHours} />
        {term !== '' && term.length < 3 && (
          <span className="text-xs text-muted-foreground">Ketik minimal 3 huruf untuk mencari.</span>
        )}
      </div>
      <InlineError error={devices.error} />
      {/* Filter baru memulai tampilan dari awal. */}
      <Tail key={JSON.stringify([filter, hours])} filter={filter} hours={Number(hours)} />
    </>
  )
}

function Tail({ filter, hours }: { filter: Record<string, string>; hours: number }) {
  const [live, setLive] = useState(true)
  const [older, setOlder] = useState<{ items: DeviceLog[]; next: string | null }>()
  const box = useRef<HTMLDivElement>(null)
  /** Jarak dari bawah yang dipertahankan saat log lama disisipkan di atas. */
  const fromBottom = useRef(0)
  useLogTopic(live)
  const query = useQuery({
    queryKey: ['logs', filter, hours],
    enabled: live,
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const from = new Date(Date.now() - hours * 3_600_000).toISOString()
      return (await api.get<LogPage>('/logs', { params: { ...filter, from, limit: LIMIT } })).data
    },
  })
  const next = older ? older.next : query.data?.next_cursor
  const more = useMutation({
    mutationFn: async () => {
      const params = {
        ...filter,
        limit: LIMIT,
        cursor: next,
        from: query.data?.from,
        to: query.data?.to,
      }
      return (await api.get<LogPage>('/logs', { params })).data
    },
    onSuccess: (page) => {
      const el = box.current
      if (el) fromBottom.current = el.scrollHeight - el.scrollTop
      setOlder({ items: [...(older?.items ?? []), ...page.items], next: page.next_cursor })
    },
  })
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    if (live) el.scrollTop = el.scrollHeight
    else if (older) el.scrollTop = el.scrollHeight - fromBottom.current
  }, [live, older, query.data])

  const resume = () => {
    setOlder(undefined)
    setLive(true)
  }
  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-center gap-2 border-b p-3 text-sm">
        <span role="status" className="text-muted-foreground">
          {live ? 'Log baru tampil otomatis di bawah.' : 'Dijeda. Log baru tetap disimpan.'}
        </span>
        <Button
          className="ml-auto"
          size="sm"
          variant={live ? 'outline' : 'default'}
          onClick={() => (live ? setLive(false) : resume())}
        >
          {live ? <Pause aria-hidden /> : <Play aria-hidden />} {live ? 'Jeda' : 'Lanjutkan'}
        </Button>
      </div>
      <QueryView query={query}>
        {({ items }) => {
          const rows = [...items, ...(older?.items ?? [])].toReversed()
          if (rows.length === 0) {
            return (
              <EmptyState icon={ScrollText} title="Tidak ada log di rentang ini">
                Log masuk setelah collector aktif dan switch mengirim syslog atau trap ke server ini.
              </EmptyState>
            )
          }
          return (
            <div
              ref={box}
              role="log"
              aria-live="off"
              aria-label="Log perangkat"
              // Bisa digulir dengan keyboard.
              tabIndex={0}
              className="h-[65svh] overflow-y-auto"
              onScroll={({ currentTarget: el }) => {
                // Menggulir ke atas berarti sedang membaca, jadi jangan ditarik ke bawah lagi.
                if (live && el.scrollHeight - el.scrollTop - el.clientHeight > BOTTOM_PX) setLive(false)
              }}
            >
              {next && (
                <div className="p-2 text-center">
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={more.isPending}
                    onClick={() => {
                      setLive(false)
                      more.mutate()
                    }}
                  >
                    {more.isPending ? 'Memuat...' : 'Muat yang lebih lama'}
                  </Button>
                </div>
              )}
              <InlineError error={more.error} />
              <ul className="divide-y text-sm">
                {rows.map((log) => (
                  <Row key={log.id} log={log} />
                ))}
              </ul>
            </div>
          )
        }}
      </QueryView>
    </Card>
  )
}

function Row({ log }: { log: DeviceLog }) {
  const tone = log.severity == null || log.severity > 4 ? PLAIN : log.severity === 4 ? WARN : BAD
  const place = [log.pop_name, log.source_ip].filter(Boolean).join(', ')
  return (
    <li className="grid gap-x-3 gap-y-1 px-3 py-1.5 md:grid-cols-[10.5rem_11rem_7.5rem_1fr]">
      <time
        dateTime={log.received_at}
        className="text-muted-foreground tabular-nums"
        title={log.source_timestamp ? `Jam perangkat: ${stamp(log.source_timestamp)}` : undefined}
      >
        {stamp(log.received_at)}
      </time>
      <span className="min-w-0 truncate" title={place}>
        {log.device_id ? (
          <Link to={`/devices/${log.device_id}`} className="hover:underline">
            {log.device_name}
          </Link>
        ) : (
          `${log.source_ip} (belum terdaftar)`
        )}
      </span>
      <span>
        <Badge variant="outline" className={tone}>
          {log.severity == null ? 'Tanpa tingkat' : (LEVELS[log.severity] ?? log.severity)}
        </Badge>
      </span>
      <span className="min-w-0 font-mono text-xs leading-5 break-words whitespace-pre-wrap">
        {log.app_name && <span className="text-muted-foreground">{log.app_name}: </span>}
        {log.message}
      </span>
    </li>
  )
}
