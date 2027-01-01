import type { OpticsNormal } from '@/lib/api'
import { dbm } from '@/lib/format'

/** Kenapa batas port ini tidak diusulkan; kosong bila diusulkan. */
export function unsuggestedNote({ unsuggested, readings, normal_dbm }: OpticsNormal): string | null {
  switch (unsuggested) {
    case 'few_readings':
      return `Baru ${readings} pembacaan. Butuh sekitar 1 jam data RX.`
    case 'near_minimum':
      return `Normalnya ${dbm(normal_dbm)}, sudah dekat batas terima SFP biasa. Isi manual dari datasheet.`
    default:
      return null
  }
}
