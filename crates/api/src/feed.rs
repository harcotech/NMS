//! Event mana yang diteruskan ke satu koneksi WebSocket, dan seberapa sering.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use axum::extract::ws::Utf8Bytes;
use nms_shared::events::Event;
use serde::{Deserialize, Serialize};

/// Ada event yang mungkin terlewat; klien harus memuat ulang datanya.
pub const RESYNC: &str = r#"{"type":"resync"}"#;
const LOGS: &str = r#"{"type":"logs"}"#;
/// Jeda `Feed::tick`.
pub const WINDOW: Duration = Duration::from_secs(1);
/// Di atas ini, sisa event dalam satu jendela diganti satu `resync`.
const MAX_PER_WINDOW: u32 = 50;
const RESYNC_EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topic {
    Dashboard,
    Links,
    Alerts,
    Logs,
}

impl Topic {
    pub fn of(event: &Event) -> Self {
        match event {
            Event::Metrics { .. }
            | Event::DeviceStatus { .. }
            | Event::Traffic
            | Event::Service { .. }
            | Event::Notifications
            | Event::Vpn => Self::Dashboard,
            Event::LinkEvent { .. } | Event::LinkStatus { .. } | Event::Ports { .. } => Self::Links,
            Event::Alerts { .. } | Event::ServiceAlerts { .. } | Event::System => Self::Alerts,
            Event::Logs => Self::Logs,
        }
    }
}

/// Satu pesan untuk semua koneksi.
#[derive(Debug, Clone)]
pub enum Broadcast {
    Resync,
    Event(Topic, Utf8Bytes),
}

/// Perintah dari klien.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    /// Mengganti seluruh pilihan sebelumnya.
    Subscribe { topics: BTreeSet<Topic> },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Answer<'a> {
    Subscribed { topics: &'a BTreeSet<Topic> },
    Error { message: &'static str },
}

pub struct Feed {
    topics: BTreeSet<Topic>,
    sent: u32,
    logs_waiting: bool,
    missed: bool,
    resynced: Option<Instant>,
}

impl Default for Feed {
    /// Log tidak ikut kecuali diminta: hanya halaman log yang memerlukannya.
    fn default() -> Self {
        Self {
            topics: BTreeSet::from([Topic::Dashboard, Topic::Links, Topic::Alerts]),
            sent: 0,
            logs_waiting: false,
            missed: false,
            resynced: None,
        }
    }
}

impl Feed {
    /// Jawaban untuk perintah klien.
    pub fn command(&mut self, text: &str) -> Option<Utf8Bytes> {
        let answer = match serde_json::from_str(text) {
            Ok(Command::Subscribe { topics }) => {
                self.topics = topics;
                self.logs_waiting = false;
                Answer::Subscribed {
                    topics: &self.topics,
                }
            }
            Err(_) => Answer::Error {
                message: "perintah tidak dikenal",
            },
        };
        serde_json::to_string(&answer).ok().map(Into::into)
    }

    /// Pesan yang dikirim sekarang juga, bila ada.
    pub fn offer(&mut self, message: Broadcast, now: Instant) -> Option<Utf8Bytes> {
        let (topic, text) = match message {
            Broadcast::Resync => return Some(self.resync(now)),
            Broadcast::Event(topic, text) => (topic, text),
        };
        if !self.topics.contains(&topic) {
            return None;
        }
        if topic == Topic::Logs {
            // Isinya selalu sama, jadi cukup satu per jendela.
            self.logs_waiting = true;
            return None;
        }
        if self.sent >= MAX_PER_WINDOW {
            self.missed = true;
            return None;
        }
        self.sent += 1;
        Some(text)
    }

    /// Koneksi ini tertinggal dari siaran.
    pub fn lagged(&mut self) {
        self.missed = true;
    }

    /// Dipanggil setiap `WINDOW`.
    pub fn tick(&mut self, now: Instant) -> Option<Utf8Bytes> {
        self.sent = 0;
        let due = self.resynced.is_none_or(|at| now - at >= RESYNC_EVERY);
        if self.missed && due {
            return Some(self.resync(now));
        }
        std::mem::take(&mut self.logs_waiting).then(|| LOGS.into())
    }

    fn resync(&mut self, now: Instant) -> Utf8Bytes {
        (self.missed, self.logs_waiting) = (false, false);
        self.resynced = Some(now);
        RESYNC.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(topic: Topic) -> Broadcast {
        Broadcast::Event(topic, "x".into())
    }

    #[test]
    fn logs_are_opt_in_and_merged() {
        let (mut feed, now) = (Feed::default(), Instant::now());
        assert!(feed.offer(event(Topic::Logs), now).is_none());
        assert!(feed.tick(now).is_none());
        let answer = feed.command(r#"{"type":"subscribe","topics":["logs"]}"#);
        let expected = r#"{"type":"subscribed","topics":["logs"]}"#;
        assert_eq!(answer.as_ref().map(Utf8Bytes::as_str), Some(expected));
        for _ in 0..1000 {
            assert!(feed.offer(event(Topic::Logs), now).is_none());
        }
        assert_eq!(feed.tick(now).as_ref().map(Utf8Bytes::as_str), Some(LOGS));
        assert!(feed.tick(now).is_none());
        assert!(feed.offer(event(Topic::Alerts), now).is_none());
    }

    #[test]
    fn a_flood_becomes_an_occasional_resync() {
        let (mut feed, start) = (Feed::default(), Instant::now());
        let mut sent = 0;
        let mut resyncs = 0;
        for second in 0..10 {
            let now = start + WINDOW * second;
            for _ in 0..1000 {
                sent += u32::from(feed.offer(event(Topic::Links), now).is_some());
            }
            resyncs += u32::from(feed.tick(now).is_some());
        }
        assert_eq!((sent, resyncs), (10 * MAX_PER_WINDOW, 2));
    }

    #[test]
    fn unknown_commands_change_nothing() {
        let mut feed = Feed::default();
        for bad in ["", "{}", r#"{"type":"subscribe","topics":["semua"]}"#] {
            let answer = feed.command(bad).unwrap_or_default();
            assert!(answer.contains("error"), "{bad}");
        }
        assert!(feed.offer(event(Topic::Links), Instant::now()).is_some());
    }
}
