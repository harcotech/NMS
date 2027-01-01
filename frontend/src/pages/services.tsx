import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Globe, Plus, Router } from 'lucide-react'
import { useState } from 'react'

import { Pagination } from '@/components/fields'
import { NetwatchDialog } from '@/components/netwatch-dialog'
import { ServiceDialog } from '@/components/service-dialog'
import { ServiceList } from '@/components/service-list'
import { EmptyState, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { api, type Page, type Service } from '@/lib/api'
import { usePermissions } from '@/lib/auth'

/** Batas API. Dibuat satu halaman, supaya kelompok satu router tidak terpotong. */
const LIMIT = 200

export function ServicesPage() {
  const { admin } = usePermissions()
  const [offset, setOffset] = useState(0)
  const [adding, setAdding] = useState<'service' | 'netwatch'>()
  const query = useQuery({
    queryKey: ['services', 'list', offset],
    placeholderData: keepPreviousData,
    queryFn: async () => (await api.get<Page<Service>>('/services', { params: { limit: LIMIT, offset } })).data,
  })
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Layanan</h1>
        {admin && (
          <div className="flex flex-wrap justify-end gap-2">
            <Button variant="outline" onClick={() => setAdding('netwatch')}>
              <Router aria-hidden /> Dari MikroTik
            </Button>
            <Button onClick={() => setAdding('service')}>
              <Plus aria-hidden /> Tambah layanan
            </Button>
          </div>
        )}
      </div>
      <QueryView query={query}>
        {({ items, total }) =>
          items.length === 0 ? (
            <Card>
              <EmptyState icon={Globe} title="Belum ada layanan yang dipantau">
                {admin
                  ? 'Tambahkan website, port, atau alamat ping. Gangguannya dikirim ke grup WhatsApp yang sama.'
                  : 'Minta admin menambahkan layanan pertama.'}
              </EmptyState>
            </Card>
          ) : (
            <>
              <ServiceList services={items} />
              <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
            </>
          )
        }
      </QueryView>
      {adding === 'service' && <ServiceDialog onClose={() => setAdding(undefined)} />}
      {adding === 'netwatch' && <NetwatchDialog onClose={() => setAdding(undefined)} />}
    </>
  )
}
