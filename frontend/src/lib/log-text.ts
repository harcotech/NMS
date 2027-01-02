/** Topik RouterOS yang menyatakan tingkat; sudah tampil sebagai label tingkat. */
const LEVEL_TOPICS = new Set(['critical', 'error', 'warning', 'info', 'debug'])

export interface LogText {
  topics: string[]
  /** Kalimat yang mudah dibaca bila pesannya dikenali, selain itu teks dari perangkat. */
  text: string
  /** Perintah yang dijalankan, bila pesannya mencatat perintah atau perubahan pengaturan. */
  command: string | null
  /** `text` adalah kalimat buatan NMS, bukan tulisan perangkat. */
  explained: boolean
}

const WAYS: Record<string, string> = {
  winbox: 'Winbox',
  ssh: 'SSH',
  telnet: 'Telnet',
  web: 'halaman web',
  api: 'API',
  ftp: 'FTP',
  local: 'konsol',
  console: 'konsol',
}
const ACTIONS: Record<string, string> = {
  added: 'menambah',
  changed: 'mengubah',
  removed: 'menghapus',
  moved: 'memindahkan',
  enabled: 'mengaktifkan',
  disabled: 'menonaktifkan',
}

/** Yang diubah, menurut sebutan RouterOS. Sebutan lain dipakai apa adanya. */
const THINGS: Record<string, string> = {
  'nat rule': 'aturan NAT',
  'filter rule': 'aturan firewall',
  'mangle rule': 'aturan mangle',
  'log rule': 'aturan log',
  'log action': 'tujuan log',
  'static dns entry': 'DNS statis',
  route: 'rute',
  address: 'alamat IP',
  device: 'interface',
  user: 'pengguna',
}

/** `tcp-msg(winbox)` dan `winbox` sama saja bagi pembaca. */
function via(way: string | undefined, from?: string) {
  const name = /\(([^)]+)\)/.exec(way ?? '')?.[1] ?? way
  return [name && `lewat ${WAYS[name] ?? name}`, from && `dari ${from}`].filter(Boolean).join(' ')
}

const port = (name: string, up: boolean) => `Port ${name} ${up ? 'tersambung' : 'putus'}`

type Rule = [RegExp, (...parts: (string | undefined)[]) => string]

/** Pesan RouterOS, tanpa topiknya. Yang tidak cocok ditampilkan apa adanya. */
const ROUTEROS: Rule[] = [
  [/^user (\S+) logged in(?: from (\S+))?(?: via (\S+))?$/, (_, user, from, way) => `${user} masuk ${via(way, from)}`],
  [/^user (\S+) logged out(?: from (\S+))?(?: via (\S+))?$/, (_, user, from, way) => `${user} keluar ${via(way, from)}`],
  [
    /^login failure for user (\S*)(?: from (\S+))?(?: via (\S+))?$/,
    (_, user, from, way) => `Gagal masuk sebagai ${user || 'pengguna kosong'} ${via(way, from)}`,
  ],
  [
    /^(\S+) link up(?: \(speed (\w+), (full|half) duplex\))?$/,
    (_, name = '', speed, duplex) =>
      [port(name, true), speed, duplex === 'half' && 'half duplex'].filter(Boolean).join(', '),
  ],
  [/^(\S+) link down$/, (_, name = '') => port(name, false)],
  [/^<(.+)>: (dis)?connected$/, (_, name, off) => `Sesi ${name} ${off ? 'terputus' : 'tersambung'}`],
  [
    /^event (up|down) \[ ?(.+?) ?\]$/,
    (_, state, name) => `Pantauan ${name} ${state === 'up' ? 'kembali normal' : 'tidak menjawab'}`,
  ],
  [
    /^(.+?) (added|changed|removed|moved|enabled|disabled) by (?:([\w()-]+):)?([^\s@:]+)(?:@(\S+))?$/,
    (_, what = '', action = '', way, user, from) =>
      `${user} ${ACTIONS[action]} ${THINGS[what] ?? what} ${via(way, from)}`,
  ],
]

/** Kode `%BAGIAN-TINGKAT-NAMA: ` dari Cisco dan Zyxel, tanpa kodenya. */
const CODED: Rule[] = [
  [
    /^(?:Interface|Line protocol on Interface) (\S+), changed state to (administratively )?(up|down)$/,
    (_, name = '', admin, state) => (admin ? `Port ${name} dimatikan admin` : port(name, state === 'up')),
  ],
  [/^Configured from (\S+) by (\S+)(?: on \S+)?(?: \((\S+)\))?$/, (_, way, user, from) => `${user} mengubah pengaturan ${via(way, from)}`],
]

function explain(rules: Rule[], text: string): string | null {
  for (const [pattern, say] of rules) {
    const found = pattern.exec(text)
    if (found) return say(...found).trim()
  }
  return null
}

/** Nama port di trap `linkDown` dan `linkUp`: ifDescr, lalu ifName. */
function trapPort(varbinds: string): string | null {
  for (const column of ['2\\.2\\.1\\.2', '31\\.1\\.1\\.1\\.1']) {
    const name = new RegExp(` 1\\.3\\.6\\.1\\.2\\.1\\.${column}\\.\\d+="?([^"]+?)"?(?= 1\\.3\\.6\\.|$)`).exec(varbinds)?.[1]
    if (name) return name
  }
  return null
}

/**
 * Mengubah pesan perangkat menjadi kalimat yang mudah dibaca: RouterOS (`topik,topik isi (/perintah)`), Cisco dan
 * Zyxel (`%BAGIAN-TINGKAT-NAMA: isi`), dan trap port. Pesan yang tidak dikenali ditampilkan dengan kata aslinya.
 */
export function splitLog(message: string): LogText {
  const plain = { topics: [], text: message, command: null, explained: false }
  const [, head, body] = /^([a-z0-9-]+(?:,[a-z0-9-]+)+) (.+)$/s.exec(message) ?? []
  const topics = head?.split(',') ?? []
  if (body && topics.some((topic) => LEVEL_TOPICS.has(topic))) {
    const [, text = body, command = null] = /^(.+?)\s+\((\/[a-z].*)\)$/s.exec(body) ?? []
    const said = explain(ROUTEROS, text)
    return {
      topics: topics.filter((topic) => !LEVEL_TOPICS.has(topic)),
      text: said ?? text,
      command,
      explained: said !== null,
    }
  }
  const trap = /^link(Up|Down)(?= |$)/.exec(message)
  if (trap) {
    const name = trapPort(message)
    const up = trap[1] === 'Up'
    return { ...plain, text: name ? port(name, up) : `Ada port yang ${up ? 'tersambung' : 'putus'}`, explained: true }
  }
  // Nomor urut, jam, dan nama switch di depan kode hanya ada di log yang tersimpan sebelum v1.10.8.
  const coded = /^(?:\d+: )?(?:\d{4}\/\d\d\/\d\d \d\d:\d\d:\d\d: \S+: )?%([A-Z0-9_]+)-\d-([A-Z0-9_]+): (.+)$/s.exec(message)
  if (!coded) return plain
  const [, part = '', name, text = ''] = coded
  const typed = name === 'COMMAND' && /^\(\d+\) ?(\S+): (.+)$/s.exec(text)
  if (typed) return { ...plain, text: `${typed[1]} menjalankan perintah`, command: typed[2] ?? null, explained: true }
  const said = explain(CODED, text)
  return { topics: said ? [] : [part.toLowerCase()], text: said ?? text, command: null, explained: said !== null }
}
