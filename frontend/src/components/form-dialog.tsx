import type { UseMutationResult } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { fieldErrors } from '@/lib/api'

/** Error per field ditampilkan pemanggil di field-nya; sisanya tampil di sini. */
export function FormDialog({
  title,
  description,
  save,
  action = 'Simpan',
  ready = true,
  onClose,
  children,
}: {
  title: string
  description: string
  save: UseMutationResult<unknown, unknown, void>
  action?: string
  /** `false` selama pilihan wajib belum diisi. */
  ready?: boolean
  onClose: () => void
  children: ReactNode
}) {
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      {/* Kolom minmax(0,1fr): isi yang panjang, seperti contoh perintah, digeser di tempatnya sendiri. */}
      <DialogContent className="max-h-[90svh] grid-cols-[minmax(0,1fr)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault()
            save.mutate()
          }}
        >
          {children}
          {save.isError && Object.keys(fieldErrors(save.error)).length === 0 && (
            <InlineError error={save.error} />
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Batal
            </Button>
            <Button type="submit" disabled={save.isPending || !ready}>
              {save.isPending ? 'Menyimpan...' : action}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
