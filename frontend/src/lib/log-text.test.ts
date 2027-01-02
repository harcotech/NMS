import { expect, it } from 'vitest'

import { splitLog } from '@/lib/log-text'

it('memisahkan topik dan perintah dari pesan RouterOS', () => {
  expect(splitLog('system,info log rule changed by winbox:admin@192.0.2.1 (/system logging set *1 prefix="")')).toEqual({
    topics: ['system'],
    text: 'admin mengubah aturan log lewat Winbox dari 192.0.2.1',
    command: '/system logging set *1 prefix=""',
    explained: true,
  })
  expect(splitLog('dhcp,info dhcp1 assigned 192.0.2.9 to AA:BB')).toEqual({
    topics: ['dhcp'],
    text: 'dhcp1 assigned 192.0.2.9 to AA:BB',
    command: null,
    explained: false,
  })
})

it.each([
  ['system,info,account user admin logged in from 192.0.2.1 via winbox', 'admin masuk lewat Winbox dari 192.0.2.1'],
  ['system,info,account user admin logged out from 192.0.2.1 via ssh', 'admin keluar lewat SSH dari 192.0.2.1'],
  ['system,info,account user admin logged in via local', 'admin masuk lewat konsol'],
  [
    'system,error,critical login failure for user root from 192.0.2.1 via telnet',
    'Gagal masuk sebagai root lewat Telnet dari 192.0.2.1',
  ],
  ['interface,info sfp1 link up (speed 10G, full duplex)', 'Port sfp1 tersambung, 10G'],
  ['interface,info ether2 link up (speed 100M, half duplex)', 'Port ether2 tersambung, 100M, half duplex'],
  ['interface,info sfp2/POP-A link down', 'Port sfp2/POP-A putus'],
  ['ovpn,info <ovpn-kantor>: disconnected', 'Sesi ovpn-kantor terputus'],
  ['netwatch,info event up [ Meta ]', 'Pantauan Meta kembali normal'],
  ['netwatch,info event down [ DNS Google ]', 'Pantauan DNS Google tidak menjawab'],
  ['system,info filter rule added by tcp-msg(winbox):admin@192.0.2.1', 'admin menambah aturan firewall lewat Winbox dari 192.0.2.1'],
  ['system,info device changed by admin', 'admin mengubah interface'],
  ['system,info script removed by ssh:admin@192.0.2.1', 'admin menghapus script lewat SSH dari 192.0.2.1'],
  ['%LINK-3-UPDOWN: Interface Gi0/1, changed state to down', 'Port Gi0/1 putus'],
  ['%LINEPROTO-5-UPDOWN: Line protocol on Interface Gi0/1, changed state to up', 'Port Gi0/1 tersambung'],
  ['%LINK-5-CHANGED: Interface Te1/1, changed state to administratively down', 'Port Te1/1 dimatikan admin'],
  ['%SYS-5-CONFIG_I: Configured from console by admin on vty0 (192.0.2.1)', 'admin mengubah pengaturan lewat konsol dari 192.0.2.1'],
  ['linkDown 1.3.6.1.2.1.2.2.1.1.3=3 1.3.6.1.2.1.2.2.1.2.3=Gi0/3 1.3.6.1.2.1.2.2.1.8.3=2', 'Port Gi0/3 putus'],
  ['linkUp 1.3.6.1.2.1.2.2.1.1.3=3', 'Ada port yang tersambung'],
])('menjelaskan "%s"', (message, text) => {
  expect(splitLog(message)).toMatchObject({ text, explained: true })
})

it('membaca perintah di log Zyxel, termasuk yang tersimpan dengan awalannya', () => {
  const body = '%CMDLINE-6-COMMAND: (1) admin: logging host 192.0.2.1 6'
  for (const message of [body, `0000000003: 2027/01/02 13:14:26: SW_01: ${body}`]) {
    expect(splitLog(message)).toEqual({
      topics: [],
      text: 'admin menjalankan perintah',
      command: 'logging host 192.0.2.1 6',
      explained: true,
    })
  }
})

it('memakai kata asli perangkat bila pesannya tidak dikenali', () => {
  for (const message of ['satu,dua tiga', 'info saja', 'a,info', 'linkDownload selesai', '100% penuh']) {
    expect(splitLog(message)).toEqual({ topics: [], text: message, command: null, explained: false })
  }
  expect(splitLog('%SYS-5-RESTART: System restarted')).toEqual({
    topics: ['sys'],
    text: 'System restarted',
    command: null,
    explained: false,
  })
})
