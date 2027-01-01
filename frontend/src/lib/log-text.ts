/** Topik RouterOS yang menyatakan tingkat; sudah tampil sebagai label tingkat. */
const LEVEL_TOPICS = new Set(['critical', 'error', 'warning', 'info', 'debug'])

export interface LogText {
  topics: string[]
  text: string
  /** Perintah yang dijalankan, bila pesannya mencatat perubahan pengaturan. */
  command: string | null
}

/**
 * Memisahkan pesan bawaan RouterOS: `topik,topik isi pesan (/perintah)`. Pesan perangkat lain dikembalikan utuh.
 */
export function splitLog(message: string): LogText {
  const [, head, body] = /^([a-z0-9-]+(?:,[a-z0-9-]+)+) (.+)$/s.exec(message) ?? []
  const topics = head?.split(',') ?? []
  if (!body || !topics.some((topic) => LEVEL_TOPICS.has(topic))) return { topics: [], text: message, command: null }
  const [, text, command] = /^(.+?)\s+\((\/[a-z].*)\)$/s.exec(body) ?? []
  return {
    topics: topics.filter((topic) => !LEVEL_TOPICS.has(topic)),
    text: text ?? body,
    command: command ?? null,
  }
}
