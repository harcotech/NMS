import { Moon, Sun } from 'lucide-react'

import { Button } from '@/components/ui/button'
import { toggleTheme, useTheme } from '@/lib/theme'

export function Brand() {
  return (
    <div className="flex items-center gap-2.5">
      <img src="/favicon.svg" alt="" className="size-9" />
      <div className="leading-tight">
        <p className="font-semibold tracking-tight">NMS</p>
        <p className="text-xs whitespace-nowrap text-muted-foreground">Harco Teknologi</p>
      </div>
    </div>
  )
}

export function ThemeToggle() {
  const dark = useTheme((s) => s.theme === 'dark')
  const label = dark ? 'Pakai mode terang' : 'Pakai mode gelap'
  return (
    <Button variant="ghost" size="icon" aria-label={label} title={label} onClick={toggleTheme}>
      {dark ? <Sun aria-hidden /> : <Moon aria-hidden />}
    </Button>
  )
}
