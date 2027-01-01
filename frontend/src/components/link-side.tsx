import { Link } from 'react-router'

import { LinkBadge } from '@/components/status'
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
      <LinkBadge admin={null} oper={side.oper_status} offUntil={side.off_until} />
    </div>
  )
}
