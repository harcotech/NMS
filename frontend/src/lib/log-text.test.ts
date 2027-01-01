import { expect, it } from 'vitest'

import { splitLog } from '@/lib/log-text'

it('memisahkan topik dan perintah dari pesan RouterOS', () => {
  expect(splitLog('system,info log rule changed by winbox:admin@192.0.2.1 (/system logging set *1 prefix="")')).toEqual({
    topics: ['system'],
    text: 'log rule changed by winbox:admin@192.0.2.1',
    command: '/system logging set *1 prefix=""',
  })
  expect(splitLog('interface,info sfp1 link up (speed 10G, full duplex)')).toEqual({
    topics: ['interface'],
    text: 'sfp1 link up (speed 10G, full duplex)',
    command: null,
  })
})

it('membiarkan pesan perangkat lain apa adanya', () => {
  for (const message of ['%LINK-3-UPDOWN: Interface Gi0/1, changed state to down', 'satu,dua tiga', 'info saja', 'a,info']) {
    expect(splitLog(message)).toEqual({ topics: [], text: message, command: null })
  }
})
