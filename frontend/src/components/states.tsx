import type { UseQueryResult } from '@tanstack/react-query'
import { CircleAlert, type LucideIcon } from 'lucide-react'
import type { ReactNode } from 'react'

import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { errorMessage } from '@/lib/api'

export function ErrorState({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  return (
    <div role="alert" className="flex flex-col items-center gap-3 px-4 py-10 text-center text-sm">
      <CircleAlert className="size-6 text-destructive" aria-hidden />
      <p>{errorMessage(error)}</p>
      {onRetry && (
        <Button variant="outline" onClick={onRetry}>
          Coba lagi
        </Button>
      )}
    </div>
  )
}

export function EmptyState({
  icon: Icon,
  title,
  children,
}: {
  icon?: LucideIcon
  title: string
  children?: ReactNode
}) {
  return (
    <div className="flex flex-col items-center gap-3 px-4 py-10 text-center text-sm">
      {Icon && (
        <span className="rounded-full bg-accent p-3 text-primary dark:text-blue-300">
          <Icon className="size-6" aria-hidden />
        </span>
      )}
      <p className="font-medium">{title}</p>
      {children && <div className="max-w-md text-muted-foreground">{children}</div>}
    </div>
  )
}

/** Keadaan kosong yang wajar, cukup satu baris. */
export function Quiet({ icon: Icon, children }: { icon: LucideIcon; children: ReactNode }) {
  return (
    <p className="flex items-center gap-2 text-sm text-muted-foreground">
      <Icon className="size-4 shrink-0" aria-hidden />
      {children}
    </p>
  )
}

export function LoadingRows({ rows = 5 }: { rows?: number }) {
  return (
    <div role="status" aria-label="Memuat" className="space-y-3 p-4">
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} className="h-6 w-full" />
      ))}
    </div>
  )
}

/** Satu pola untuk memuat, gagal, dan berisi. Data lama tetap tampil saat pengambilan ulang gagal. */
export function QueryView<T>({
  query,
  loading = <LoadingRows />,
  children,
}: {
  query: UseQueryResult<T>
  loading?: ReactNode
  children: (data: T) => ReactNode
}) {
  if (query.data !== undefined) {
    return (
      <>
        {query.isError && <InlineError error={query.error} prefix="Data mungkin sudah usang." />}
        {children(query.data)}
      </>
    )
  }
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />
  return loading
}

export function InlineError({ error, prefix }: { error: unknown; prefix?: string }) {
  if (!error) return null
  return (
    <p role="alert" className="flex items-start gap-2 p-2 text-sm text-destructive">
      <CircleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
      {prefix} {errorMessage(error)}
    </p>
  )
}
