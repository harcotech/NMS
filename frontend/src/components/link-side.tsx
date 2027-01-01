import { Link } from 'react-router'

import { LinkBadge, OtdrBadge } from '@/components/status'
import type { LinkSide } from '@/lib/api'

export function LinkSideView({ side }: { side: LinkSide }) {
  return (
    <div className="space-y-1 text-sm">
      <p className="font-medium">{side.pop_name ?? 'Tanpa POP'}</p>
      <p className="text-muted-foreground">
        <Link to={`/devices/${side.device_id}`} className="hover:underline">
          {side.device_name}
        </Link>{' '}
        {side.if_name ?? `#${side.if_index}`}
      </p>
      <div className="flex flex-wrap gap-1">
        {/* Status port baru terbaca pada polling berikutnya. */}
        <LinkBadge admin={side.otdr_until ? 2 : null} oper={side.oper_status} />
        {side.otdr_until && <OtdrBadge until={side.otdr_until} />}
      </div>
    </div>
  )
}
