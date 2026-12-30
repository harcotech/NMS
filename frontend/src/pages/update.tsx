import { useMutation, useQueryClient } from '@tanstack/react-query'
import { CircleAlert, CircleCheck, Download, LoaderCircle, RefreshCw, ServerCog } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { Confirm } from '@/components/confirm'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { api, type UpdateStatus } from '@/lib/api'
import { ago, stamp } from '@/lib/format'
import { RELEASES } from '@/lib/releases'
import { isBusy, UPDATE_KEY, useUpdate } from '@/lib/update'

/** Server mengambil permintaan dalam hitungan detik; lebih dari ini berarti layanannya tidak jalan. */
const PICKUP_MS = 60_000

/** Nomor versi, atau awal kode commit bila belum bernomor. */
const label = (version: string | null, commit: string | null) => version ?? commit?.slice(0, 7) ?? '-'

export function UpdatePage() {
  const client = useQueryClient()
  const query = useUpdate(true)
  const [asking, setAsking] = useState(false)
  const refresh = () => client.invalidateQueries({ queryKey: UPDATE_KEY })
  const check = useMutation({
    mutationFn: () => api.post('/system/update/check'),
    // Hasil pemeriksaan muncul beberapa detik kemudian.
    onSuccess: () => new Promise((done) => setTimeout(done, 5000)).then(refresh),
  })
  const start = useMutation({
    mutationFn: () => api.post('/system/update'),
    onSuccess: async () => {
      setAsking(false)
      await refresh()
    },
  })
  const busy = isBusy(query.data)
  const outdated = Boolean(query.data?.latest && query.data.latest !== query.data.current)

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Pembaruan</h1>
        {query.data?.available && !busy && (
          <Button variant="outline" disabled={check.isPending} onClick={() => check.mutate()}>
            <RefreshCw className={check.isPending ? 'animate-spin' : ''} aria-hidden /> Periksa sekarang
          </Button>
        )}
      </div>
      <InlineError error={check.error} />
      {busy && query.isError ? (
        <Card className="p-6">
          <Working title="NMS sedang dimulai ulang">Halaman ini tersambung lagi sendiri.</Working>
        </Card>
      ) : (
        <QueryView query={query}>
          {(data) =>
            data.available ? (
              <>
                <LastRun data={data} />
                <Versions
                  data={data}
                  outdated={outdated}
                  busy={busy}
                  onUpdate={() => {
                    start.reset()
                    setAsking(true)
                  }}
                />
              </>
            ) : (
              <Card>
                <EmptyState icon={ServerCog} title="Pembaruan dari web belum aktif">
                  Jalankan <code>sudo bash /opt/nms/deploy.sh</code> di server sekali lagi. Setelah itu pembaruan cukup
                  dari halaman ini.
                </EmptyState>
              </Card>
            )
          }
        </QueryView>
      )}
      <History />
      {asking && (
        <Confirm
          title={
            outdated
              ? `Perbarui ke ${label(query.data?.latest_version ?? null, query.data?.latest ?? null)}?`
              : 'Pasang ulang versi ini?'
          }
          action="Perbarui"
          pending={start.isPending}
          error={start.error}
          onConfirm={() => start.mutate()}
          onClose={() => setAsking(false)}
        >
          Database dicadangkan dulu, lalu server mengunduh versi yang sudah dirakit GitHub. Bila hasilnya tidak tersedia,
          server merakit sendiri dan itu bisa 30 menit atau lebih. NMS tetap berjalan sampai versi baru siap. Saat berganti versi, halaman dan pemantauan terputus sebentar.
        </Confirm>
      )}
    </>
  )
}

function Working({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div role="status" className="flex items-start gap-3">
      <LoaderCircle className="mt-0.5 size-5 shrink-0 animate-spin text-primary dark:text-blue-300" aria-hidden />
      <div className="space-y-1">
        <p className="font-medium">{title}</p>
        <div className="text-sm text-muted-foreground">{children}</div>
      </div>
    </div>
  )
}

function LastRun({ data }: { data: UpdateStatus }) {
  const { run, requested_at: requested } = data
  const now = useNow()
  // Hanya ditawarkan bila pembaruannya selesai selagi halaman ini terbuka.
  const [watched, setWatched] = useState(false)
  if (run?.state === 'running' && !watched) setWatched(true)

  if (requested) {
    const late = now - Date.parse(requested) > PICKUP_MS
    return (
      <Card className="p-6">
        <Working title="Menunggu server memulai pembaruan">
          {late
            ? 'Server belum menanggapi. Mungkin pemasangan lain sedang berjalan, atau layanan nms-request.path di server mati.'
            : 'Biasanya hanya beberapa detik.'}
        </Working>
      </Card>
    )
  }
  if (!run) return null
  if (run.state === 'running') {
    return (
      <Card className="p-6">
        <Working title={run.step ?? 'Memulai pembaruan'}>
          Dimulai {ago(run.started_at)}. Halaman ini boleh ditutup; pembaruan tetap berjalan di server.
        </Working>
      </Card>
    )
  }
  if (run.state === 'failed') {
    return (
      <Card className="gap-3 p-6">
        <p role="alert" className="flex items-start gap-2 font-medium text-destructive">
          <CircleAlert className="mt-0.5 size-5 shrink-0" aria-hidden />
          Pembaruan gagal: {run.error ?? 'penyebabnya ada di log.'}
        </p>
        <p className="text-sm text-muted-foreground">
          {stamp(run.finished_at)}
          {run.step && ` pada langkah "${run.step}"`}
        </p>
        <details className="text-sm">
          <summary className="cursor-pointer">Lihat akhir log</summary>
          <pre className="mt-2 max-h-80 overflow-auto rounded-lg bg-muted p-3 text-xs">{run.log.join('\n')}</pre>
        </details>
      </Card>
    )
  }
  return (
    <Card className="flex-row flex-wrap items-center justify-between gap-3 p-6">
      <p className="flex items-center gap-2">
        <CircleCheck className="size-5 text-green-700 dark:text-green-400" aria-hidden />
        Pembaruan terakhir berhasil, {stamp(run.finished_at)}
      </p>
      {watched && <Button onClick={() => window.location.reload()}>Muat ulang halaman</Button>}
    </Card>
  )
}

function Versions({
  data,
  outdated,
  busy,
  onUpdate,
}: {
  data: UpdateStatus
  outdated: boolean
  busy: boolean
  onUpdate: () => void
}) {
  return (
    <Card className="gap-4 p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-1">
          <p className="font-medium">
            {outdated ? 'Versi baru tersedia' : data.building ? 'Versi baru sedang disiapkan' : 'NMS sudah versi terbaru'}
          </p>
          <p className="text-sm text-muted-foreground">
            Terpasang <Version number={data.current_version} commit={data.current} />
            {outdated && (
              <>
                , terbaru <Version number={data.latest_version} commit={data.latest} />
              </>
            )}
            . Diperiksa {ago(data.checked_at)}.
          </p>
        </div>
        {(outdated || !data.building) && (
          <Button variant={outdated ? 'default' : 'outline'} disabled={busy} onClick={onUpdate}>
            <Download aria-hidden /> {outdated ? 'Perbarui sekarang' : 'Pasang ulang'}
          </Button>
        )}
      </div>
      {data.check_error && (
        <p role="alert" className="flex items-start gap-2 text-sm text-destructive">
          <CircleAlert className="mt-0.5 size-4 shrink-0" aria-hidden /> {data.check_error}
        </p>
      )}
      {data.building && (
        <p className="flex items-start gap-2 text-sm">
          <LoaderCircle className="mt-0.5 size-4 shrink-0 animate-spin text-primary dark:text-blue-300" aria-hidden />
          {data.building} masih dirakit di GitHub, dan bisa dipasang dari sini setelah selesai.
        </p>
      )}
      {!outdated && !data.building && (
        <p className="text-sm text-muted-foreground">
          Pasang ulang mengambil perbaikan keamanan PostgreSQL dan image dasar. Cukup sebulan sekali.
        </p>
      )}
      {data.commits.length > 0 && (
        <ul className="divide-y border-t text-sm">
          {data.commits.map((commit) => (
            <li key={commit.id} className="flex flex-wrap justify-between gap-x-4 gap-y-1 py-2">
              <span className="min-w-0 break-words">
                {commit.version && (
                  <>
                    <Version number={commit.version} commit={commit.id} />{' '}
                  </>
                )}
                {commit.subject}
              </span>
              <span className="text-muted-foreground">{stamp(commit.at)}</span>
            </li>
          ))}
        </ul>
      )}
    </Card>
  )
}

function History() {
  return (
    <Card className="gap-2 p-6">
      <h2 className="font-medium">Riwayat versi</h2>
      <p className="text-sm text-muted-foreground">
        Semua yang ada di daftar ini sudah terpasang. Tanggalnya adalah tanggal rilis.
      </p>
      <div className="divide-y border-t text-sm">
        {RELEASES.map(({ version, date, title, features }, index) => (
          <details key={`${version} ${date}`} open={index === 0} className="py-3">
            <summary className="cursor-pointer wrap-anywhere">
              <span className="font-medium">
                {version} · {title}
              </span>{' '}
              <span className="whitespace-nowrap text-muted-foreground">{date}</span>
            </summary>
            <ul className="mt-2 list-disc space-y-1 pl-8">
              {features.map((feature) => (
                <li key={feature}>{feature}</li>
              ))}
            </ul>
          </details>
        ))}
      </div>
    </Card>
  )
}

/** Kode commit lengkapnya tampil saat disorot, untuk dicocokkan dengan GitHub. */
function Version({ number, commit }: { number: string | null; commit: string | null }) {
  return (
    <code className="font-medium text-foreground" title={commit ?? undefined}>
      {label(number, commit)}
    </code>
  )
}

function useNow() {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 5000)
    return () => clearInterval(timer)
  }, [])
  return now
}
