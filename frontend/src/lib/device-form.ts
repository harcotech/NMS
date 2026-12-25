import type { AuthProtocol, Device, DeviceInput, PrivProtocol, SnmpInput, SnmpVersion } from '@/lib/api'

/** Pilihan kosong; komponen Select tidak menerima nilai ''. */
export const NO_POP = 'none'

export interface DeviceForm {
  pop_id: string
  name: string
  hostname_or_ip: string
  vendor: string
  model: string
  snmp_port: string
  poll_interval_sec: string
  enabled: boolean
  /** Saat mengubah perangkat, kredensial lama dipakai kecuali ini dinyalakan. */
  replaceSnmp: boolean
  version: SnmpVersion
  community: string
  username: string
  level: 'noAuthNoPriv' | 'authNoPriv' | 'authPriv'
  authProtocol: AuthProtocol
  authPassword: string
  privProtocol: PrivProtocol
  privPassword: string
}

export function initialForm(device?: Device): DeviceForm {
  return {
    pop_id: device?.pop_id ?? NO_POP,
    name: device?.name ?? '',
    hostname_or_ip: device?.hostname_or_ip ?? '',
    vendor: device?.vendor ?? '',
    model: device?.model ?? '',
    snmp_port: String(device?.snmp_port ?? 161),
    poll_interval_sec: String(device?.poll_interval_sec ?? 60),
    enabled: device?.enabled ?? true,
    replaceSnmp: !device,
    version: device?.snmp.version ?? 'v2c',
    community: '',
    username: device?.snmp.username ?? '',
    level: device?.snmp.security_level ?? 'authPriv',
    authProtocol: device?.snmp.auth_protocol ?? 'sha256',
    authPassword: '',
    privProtocol: device?.snmp.priv_protocol ?? 'aes128',
    privPassword: '',
  }
}

function snmpInput(form: DeviceForm): SnmpInput {
  if (form.version === 'v2c') return { version: 'v2c', community: form.community }
  const auth = { protocol: form.authProtocol, password: form.authPassword }
  const privacy = { protocol: form.privProtocol, password: form.privPassword }
  return {
    version: 'v3',
    username: form.username.trim(),
    ...(form.level !== 'noAuthNoPriv' && { auth }),
    ...(form.level === 'authPriv' && { privacy }),
  }
}

export function createPayload(form: DeviceForm): DeviceInput {
  return {
    name: form.name.trim(),
    hostname_or_ip: form.hostname_or_ip.trim(),
    vendor: form.vendor.trim() || null,
    model: form.model.trim() || null,
    snmp_port: Number(form.snmp_port),
    poll_interval_sec: Number(form.poll_interval_sec),
    enabled: form.enabled,
    pop_id: form.pop_id === NO_POP ? null : form.pop_id,
    snmp: snmpInput(form),
  }
}

/**
 * Hanya field yang berubah. Alamat, port, dan kredensial khusus admin, jadi mengirimnya tanpa
 * perubahan akan membuat permintaan operator ditolak.
 */
export function updatePayload(form: DeviceForm, device: Device): Partial<DeviceInput> {
  const { snmp, ...next } = createPayload(form)
  const changed = Object.entries(next).filter(([key, value]) => device[key as keyof typeof next] !== value)
  return { ...(Object.fromEntries(changed) as Partial<DeviceInput>), ...(form.replaceSnmp && { snmp }) }
}
