import { useMutation } from '@tanstack/react-query'
import { Copy } from 'lucide-react'

import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'

export function CopyButton({ text, label, icon = false }: { text: string; label: string; icon?: boolean }) {
  const copy = useMutation({
    mutationFn: async () => {
      // Tidak ada di halaman tanpa HTTPS.
      if (!navigator.clipboard) throw new Error('Browser menolak menyalin. Pilih teksnya lalu tekan Ctrl+C.')
      await navigator.clipboard.writeText(text)
    },
  })
  const status = copy.isSuccess ? 'Tersalin' : label
  return (
    <>
      <Button
        type="button"
        size={icon ? 'icon-sm' : 'default'}
        variant={icon ? 'ghost' : 'default'}
        aria-label={status}
        title={status}
        onClick={() => copy.mutate()}
      >
        <Copy aria-hidden />
        {!icon && status}
      </Button>
      <InlineError error={copy.error} />
    </>
  )
}
