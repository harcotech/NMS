import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { Pause, Play, ScrollText } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'

import { SelectField } from '@/components/fields'
import { LogList } from '@/components/log-list'
import { ALL, PopFilter } from '@/components/pop-filter'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { api, type Device, type DeviceLog, fetchAll, type LogPage } from '@/lib/api'
import { useDebounced } from '@/lib/debounce'
import { LIVE, useLive, useLogTopic } from '@/lib/live'

const LIMIT = 100
const ORIGINAL_KEY = 'nms-log-original'
/** Dianggap masih mengikuti log terbaru bila sejauh ini dari bawah. */
const BOTTOM_PX = 40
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
  const [original, setOriginal] = useState(() => localStorage.getItem(ORIGINAL_KEY) !== null)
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
          aria-label="Cari teks asli log"
          placeholder="Cari teks asli log"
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
        <div className="flex h-9 items-center gap-2">
          <Switch
            id="log-original"
            checked={original}
            onCheckedChange={(next) => {
              setOriginal(next)
              if (next) localStorage.setItem(ORIGINAL_KEY, '1')
              else localStorage.removeItem(ORIGINAL_KEY)
            }}
          />
          <Label htmlFor="log-original" className="font-normal">
            Teks asli
          </Label>
        </div>
        {term !== '' && term.length < 3 && (
          <span className="text-xs text-muted-foreground">Ketik minimal 3 huruf untuk mencari.</span>
        )}
      </div>
      <InlineError error={devices.error} />
      {/* Filter baru memulai tampilan dari awal. */}
      <Tail
        key={JSON.stringify([filter, hours])}
        filter={filter}
        hours={Number(hours)}
        // Pencarian mencocokkan teks asli, jadi teks itu perlu terlihat.
        original={original || term.length >= 3}
      />
    </>
  )
}

function Tail({ filter, hours, original }: { filter: Record<string, string>; hours: number; original: boolean }) {
  const [live, setLive] = useState(true)
  const [older, setOlder] = useState<{ items: DeviceLog[]; next: string | null }>()
  const box = useRef<HTMLDivElement>(null)
  /** Jarak dari bawah yang dipertahankan saat log lama disisipkan di atas. */
  const fromBottom = useRef(0)
  useLogTopic(live)
  const connection = useLive((s) => s.status)
  const following = live && connection === 'open'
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
  }, [live, older, query.data, original])

  const resume = () => {
    setOlder(undefined)
    setLive(true)
  }
  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-center gap-2 border-b p-3 text-sm">
        <span role="status" className="flex items-center gap-2 text-muted-foreground">
          <span className={`size-2 shrink-0 rounded-full ${following ? 'bg-[#0ca30c]' : 'bg-slate-400'}`} aria-hidden />
          {!live && 'Dijeda. Log baru tetap disimpan.'}
          {live && (following ? 'Log baru tampil otomatis di bawah.' : LIVE[connection])}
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
              <LogList logs={rows} original={original} />
            </div>
          )
        }}
      </QueryView>
    </Card>
  )
}
