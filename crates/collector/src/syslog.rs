//! Parser syslog RFC 5424, RFC 3164, dan variasi umum di switch. Pesan yang tidak dikenali tetap disimpan
//! utuh; bagian yang tidak terbaca dibiarkan kosong, bukan ditebak.

use nms_shared::timezone::AppTimezone;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Sama dengan batas kolom `device_logs.message`.
pub const MAX_MESSAGE: usize = 8192;
const MAX_NAME: usize = 255;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub facility: Option<i16>,
    pub severity: Option<i16>,
    pub hostname: Option<String>,
    pub app_name: Option<String>,
    pub text: String,
    /// Menurut jam perangkat.
    pub timestamp: Option<OffsetDateTime>,
}

/// `None` bila isinya kosong.
pub fn parse(raw: &[u8], zone: &AppTimezone, received_at: OffsetDateTime) -> Option<Message> {
    let raw = raw.get(..raw.len().min(MAX_MESSAGE)).unwrap_or(raw);
    // PostgreSQL menolak NUL dalam teks.
    let text = String::from_utf8_lossy(raw).replace('\0', "");
    let text = text.trim();
    let (priority, rest) = priority(text);
    let mut message = Message {
        facility: priority.map(|p| p / 8),
        severity: priority.map(|p| p % 8),
        ..Message::default()
    };
    if let Some(body) = rest
        .strip_prefix("1 ")
        .and_then(|r| rfc5424(r, &mut message))
    {
        message.text = body.to_owned();
    } else {
        message.text = rfc3164(rest, &mut message, zone, received_at).to_owned();
    }
    if message.severity.is_none() {
        message.severity = topic_severity(&message.text);
    }
    hide_secrets(&mut message.text);
    // Karakter pengganti UTF-8 bisa membuat teks lebih panjang dari aslinya.
    truncate(&mut message.text, MAX_MESSAGE);
    for name in [&mut message.hostname, &mut message.app_name]
        .into_iter()
        .flatten()
    {
        truncate(name, MAX_NAME);
    }
    (!message.text.is_empty()).then_some(message)
}

pub fn truncate(text: &mut String, limit: usize) {
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
    }
}

fn priority(text: &str) -> (Option<i16>, &str) {
    text.strip_prefix('<')
        .and_then(|rest| rest.split_once('>'))
        .filter(|(digits, _)| (1..=3).contains(&digits.len()))
        .and_then(|(digits, rest)| Some((digits.parse().ok()?, rest)))
        .filter(|(value, _)| (0..=191).contains(value))
        .map_or((None, text), |(value, rest)| {
            (Some(value), rest.trim_start())
        })
}

/// Format bawaan RouterOS tidak punya prioritas, tetapi diawali topik yang memuat tingkatnya, misalnya
/// `system,error,critical login failure`. Yang paling gawat berlaku; pesannya tidak diubah.
fn topic_severity(text: &str) -> Option<i16> {
    let (topics, _) = text.split_once(' ')?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b',' || b == b'-';
    if !topics.contains(',') || !topics.bytes().all(plain) {
        return None;
    }
    topics
        .split(',')
        .filter_map(|topic| match topic {
            "critical" => Some(2),
            "error" => Some(3),
            "warning" => Some(4),
            "info" => Some(6),
            "debug" => Some(7),
            _ => None,
        })
        .min()
}

/// `TIMESTAMP HOST APP PROCID MSGID SD [MSG]`; tanda `-` berarti kosong.
fn rfc5424<'a>(rest: &'a str, message: &mut Message) -> Option<&'a str> {
    let mut parts = rest.splitn(6, ' ');
    let stamp = parts.next()?;
    let [host, app, _process, _id] = [parts.next()?, parts.next()?, parts.next()?, parts.next()?];
    let data = parts.next()?;
    let timestamp = match stamp {
        "-" => None,
        stamp => Some(OffsetDateTime::parse(stamp, &Rfc3339).ok()?),
    };
    let body = match data.strip_prefix('-') {
        Some(body) => body,
        None => structured_data_end(data)?,
    };
    let named = |value: &str| (value != "-").then(|| value.to_owned());
    message.timestamp = timestamp;
    message.hostname = named(host);
    message.app_name = named(app);
    let body = body.trim_start().trim_start_matches('\u{feff}');
    // Beberapa perangkat hanya mengisi structured data.
    Some(if body.is_empty() { data } else { body })
}

/// Sisa teks setelah `[id a="b"][...]`. Kurung siku di dalam tanda kutip bukan penutup.
fn structured_data_end(data: &str) -> Option<&str> {
    let (mut inside, mut quoted, mut escaped) = (false, false, false);
    for (at, c) in data.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' if inside => quoted = !quoted,
            '[' if !inside => inside = true,
            ']' if inside && !quoted => inside = false,
            _ if inside => {}
            _ => return (at > 0).then(|| data.get(at..)).flatten(),
        }
    }
    (!inside && !data.is_empty()).then_some("")
}

fn rfc3164<'a>(
    text: &'a str,
    message: &mut Message,
    zone: &AppTimezone,
    received_at: OffsetDateTime,
) -> &'a str {
    // Cisco: `123: *Dec 25 10:15:42.123 WIB: %LINK-3-UPDOWN: ...`. Bintang berarti jam belum sinkron.
    let start = match text.split_once(": ") {
        Some((number, rest))
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            rest
        }
        _ => text,
    };
    let start = start.trim_start_matches(['*', '.']);
    if let Some((at, host, body)) = slash_time(start, zone, received_at) {
        message.timestamp = at;
        message.hostname = Some(host.to_owned());
        return body;
    }
    if let Some((stamp, rest)) = start.split_once(' ')
        && let Ok(at) = OffsetDateTime::parse(stamp, &Rfc3339)
    {
        message.timestamp = Some(at);
        return header(rest, message);
    }
    let Some((at, rest)) = bsd_time(start, zone, received_at) else {
        return text;
    };
    message.timestamp = at;
    // Setelah titik dua langsung isi pesan, tanpa hostname.
    if let Some(body) = rest.strip_prefix(':') {
        return body.trim_start();
    }
    if let Some((label, body)) = rest.trim_start().split_once(": ")
        && (2..=5).contains(&label.len())
        && label.bytes().all(|b| b.is_ascii_uppercase())
    {
        if label == "UTC" || label == "GMT" {
            message.timestamp = AppTimezone::parse("UTC")
                .ok()
                .and_then(|utc| bsd_time(start, &utc, received_at)?.0);
        }
        return body;
    }
    header(rest, message)
}

/// Zyxel MGS3520 dan QTECH: `2027/01/02 13:14:26: SW-01: %CMDLINE-6-COMMAND: (1) admin: exit`.
fn slash_time<'a>(
    text: &'a str,
    zone: &AppTimezone,
    near: OffsetDateTime,
) -> Option<(Option<OffsetDateTime>, &'a str, &'a str)> {
    let (stamp, rest) = text.split_once(": ")?;
    let (host, body) = rest.split_once(": ")?;
    if !body.starts_with('%') || host.contains(char::is_whitespace) {
        return None;
    }
    let (date, clock) = stamp.split_once(' ')?;
    let (year, date) = date.split_once('/')?;
    let (month, day) = date.split_once('/')?;
    let mut clock = clock.splitn(3, ':').map(|part| part.parse().ok());
    let time = (clock.next()??, clock.next()??, clock.next()??);
    let date = (month.parse().ok()?, day.parse().ok()?);
    let at = zone.resolve(Some(year.parse().ok()?), date, time, near);
    Some((at, host, body))
}

/// Switch itu mencatat setiap perintah apa adanya, termasuk kata sandi dan community yang diketik di dalamnya.
/// Perintah boleh disingkat, misalnya `snmp-server comm`.
fn hide_secrets(text: &mut String) {
    const SECRETS: [&str; 7] = [
        "community",
        "password",
        "secret",
        "key",
        "md5",
        "sha",
        "auth",
    ];
    let Some(start) = text
        .starts_with("%CMDLINE-")
        .then(|| text.find("-COMMAND: "))
        .flatten()
    else {
        return;
    };
    let mut end = None;
    let mut at = start;
    for word in text[start..].split(' ') {
        at += word.len() + 1;
        let name = word.to_ascii_lowercase();
        if name.len() >= 3 && SECRETS.iter().any(|secret| secret.starts_with(&name)) {
            end = Some(at);
            break;
        }
    }
    if let Some(end) = end.filter(|end| *end < text.len()) {
        text.truncate(end);
        text.push_str("***");
    }
}

/// `Mmm dd [yyyy] hh:mm:ss[.mmm]`. Tanggal yang mustahil tetap dikenali, tetapi waktunya kosong.
fn bsd_time<'a>(
    text: &'a str,
    zone: &AppTimezone,
    near: OffsetDateTime,
) -> Option<(Option<OffsetDateTime>, &'a str)> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let word = |text: &'a str| {
        let text = text.trim_start();
        let end = text.find(' ').unwrap_or(text.len());
        text.split_at(end)
    };
    let (name, rest) = word(text);
    let month = i8::try_from(MONTHS.iter().position(|m| *m == name)? + 1).ok()?;
    let (day, rest) = word(rest);
    let day = day.parse().ok()?;
    let (next, after) = word(rest);
    let (year, rest) = match next.parse::<i16>() {
        Ok(year) if next.len() == 4 => (Some(year), after),
        _ => (None, rest),
    };
    let clock = rest.trim_start();
    let part = |from: usize| clock.get(from..from + 2)?.parse::<i8>().ok();
    if clock.get(2..3)? != ":" || clock.get(5..6)? != ":" {
        return None;
    }
    let time = (part(0)?, part(3)?, part(6)?);
    let rest = clock.get(8..)?;
    let rest = match rest.strip_prefix('.') {
        Some(fraction) => fraction.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    Some((zone.resolve(year, (month, day), time, near), rest))
}

/// `HOST TAG[PID]: isi`. Tag hanya dipisah bila bentuknya jelas; isi pesan tidak pernah dibuang.
fn header<'a>(rest: &'a str, message: &mut Message) -> &'a str {
    let rest = rest.trim_start();
    let Some((host, body)) = rest.split_once(' ') else {
        return rest;
    };
    // `kernel: pesan` tanpa hostname.
    let body = if host.ends_with(':') {
        rest
    } else {
        message.hostname = Some(host.to_owned());
        body.trim_start()
    };
    if let Some((tag, text)) = body.split_once(": ") {
        let name = tag.split_once('[').map_or(tag, |(name, _)| name);
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./".contains(&b);
        if !name.is_empty() && name.len() <= 48 && name.bytes().all(plain) {
            message.app_name = Some(name.to_owned());
            return text.trim_start();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const NOW: OffsetDateTime = datetime!(2026-12-25 03:15:43 UTC);
    const AT: OffsetDateTime = datetime!(2026-12-25 03:15:42 UTC);

    fn read(raw: &str) -> Message {
        AppTimezone::parse("Asia/Jakarta")
            .ok()
            .and_then(|zone| parse(raw.as_bytes(), &zone, NOW))
            .unwrap_or_default()
    }

    fn check(raw: &str, head: (Option<i16>, Option<&str>, Option<&str>), text: &str, at: bool) {
        let m = read(raw);
        let got = (m.severity, m.hostname.as_deref(), m.app_name.as_deref());
        assert_eq!(got, head, "{raw}");
        assert_eq!(m.text, text, "{raw}");
        assert_eq!(m.timestamp, at.then_some(AT), "{raw}");
    }

    #[test]
    fn standard_formats() {
        check(
            "<165>1 2026-12-25T10:15:42+07:00 sw1 ifmgr 12 ID47 [a@1 k=\"x]\\\"y\"][b@1] \u{feff}port turun",
            (Some(5), Some("sw1"), Some("ifmgr")),
            "port turun",
            true,
        );
        check(
            "<165>1 - - - - - - pesan",
            (Some(5), None, None),
            "pesan",
            false,
        );
        check(
            "<34>Dec 25 10:15:42 sw1 sshd[123]: gagal login: root",
            (Some(2), Some("sw1"), Some("sshd")),
            "gagal login: root",
            true,
        );
        assert_eq!(read("<34>Dec 25 10:15:42 sw1 su: x").facility, Some(4));
    }

    #[test]
    fn switch_dialects() {
        let cisco = "%LINK-3-UPDOWN: Interface Gi0/1, changed state to down";
        for head in [
            "123: *Dec 25 10:15:42.123: ",
            "123: Dec 25 10:15:42 WIB: ",
            ".Dec 25 2026 10:15:42: ",
            "Dec 25 03:15:42.001 UTC: ",
        ] {
            check(
                &format!("<187>{head}{cisco}"),
                (Some(3), None, None),
                cisco,
                true,
            );
        }
        check(
            "<30>Dec 25 10:15:42 MikroTik ether1 link down",
            (Some(6), Some("MikroTik"), None),
            "ether1 link down",
            true,
        );
        // Zyxel MGS3520-28FX.
        let command = "%CMDLINE-6-COMMAND: (1) admin: logging host 192.0.2.1 6";
        check(
            &format!("<190>0000000003: 2026/12/25 10:15:42: SW_01: {command}"),
            (Some(6), Some("SW_01"), None),
            command,
            true,
        );
        // Bentuk yang mirip tetapi tidak lengkap tetap utuh.
        for raw in [
            "2026/12/25 10:15:42: SW 1: %A-6-B: x",
            "2026/12/25 10:15: SW: %A-6-B: x",
            "2026/12/25 10:15:42: SW: tanpa kode",
        ] {
            check(raw, (None, None, None), raw, false);
        }
        // Bawaan RouterOS: tanpa prioritas maupun waktu; tingkatnya ada di topik.
        for (text, severity) in [
            ("interface,info ether1 link down", Some(6)),
            ("script,warning tes", Some(4)),
            ("system,error,critical login failure for user x", Some(2)),
            ("e-mail,error gagal", Some(3)),
            ("wireguard,debug x", Some(7)),
            // Bukan topik, atau topik tanpa tingkat.
            ("bridge,stp port berubah", None),
            ("info tanpa koma", None),
            ("Port1,error turun", None),
            ("system,info", None),
        ] {
            check(text, (severity, None, None), text, false);
        }
        // Prioritas dari perangkat selalu dipakai lebih dulu.
        check(
            "<28>interface,info ether1 link down",
            (Some(4), None, None),
            "interface,info ether1 link down",
            false,
        );
    }

    #[test]
    fn secrets_typed_on_the_switch_are_not_stored() {
        let logged = |command: &str| {
            let text = read(&format!(
                "<190>1: 2026/12/25 10:15:42: SW: %CMDLINE-6-COMMAND: (1) admin: {command}"
            ))
            .text;
            text.rsplit_once("admin: ").map(|(_, c)| c.to_owned())
        };
        for (command, stored) in [
            (
                "snmp-server community rahasia ro permit",
                "snmp-server community ***",
            ),
            ("snmp-server comm rahasia ro permit", "snmp-server comm ***"),
            (
                "username a privilege 15 password 0 rahasia",
                "username a privilege 15 password ***",
            ),
            (
                "snmp-server user a g v3 auth md5 rahasia",
                "snmp-server user a g v3 auth ***",
            ),
            ("show snmp community", "show snmp community"),
            ("sntp server 192.0.2.1", "sntp server 192.0.2.1"),
            ("configure terminal", "configure terminal"),
        ] {
            assert_eq!(logged(command).as_deref(), Some(stored), "{command}");
        }
        // Pesan lain tidak diubah.
        let other = "system,error login failure for user key from 192.0.2.1";
        assert_eq!(read(other).text, other);
    }

    #[test]
    fn broken_input_is_kept_as_is() {
        for raw in [
            "<999>x",
            "<>x",
            "<1",
            "<13>1 bukan-waktu a b c d e",
            "Dec 25 é0:15:42 x",
            "Dec",
            "Dec 25",
            "1 ",
            "[",
        ] {
            assert!(!read(raw).text.is_empty(), "{raw}");
        }
        // Tanggal mustahil: waktu kosong, pesan tetap ada.
        check(
            "<13>Feb 31 10:00:00 sw1 halo",
            (Some(5), Some("sw1"), None),
            "halo",
            false,
        );
        assert_eq!(read(" \0\n"), Message::default());
        let long = read(&format!("<13>{}", "é".repeat(9000)));
        assert!(long.text.len() <= MAX_MESSAGE && long.text.len() > MAX_MESSAGE - 10);
    }
}
