//! Kenali "port putus/tersambung" di teks syslog. Bila ragu, dianggap bukan event: penerima event akan
//! memeriksa ulang ke perangkat, dan polling terjadwal tetap berjalan.

use nms_shared::events::LinkState;

const MAX_NAME: usize = 128;

/// Status dan nama port.
pub fn detect(text: &str) -> Option<(LinkState, &str)> {
    cisco(text)
        .or_else(|| huawei(text))
        .or_else(|| juniper(text))
        .or_else(|| mikrotik(text))
        .or_else(|| mikrotik_ppp(text))
        .filter(|(_, name)| (1..=MAX_NAME).contains(&name.len()))
}

fn state(text: &str) -> Option<LinkState> {
    let word: &str = text
        .split(|c: char| !c.is_ascii_alphabetic())
        .find(|w| !w.is_empty())?;
    if word.eq_ignore_ascii_case("down") {
        Some(LinkState::Down)
    } else if word.eq_ignore_ascii_case("up") {
        Some(LinkState::Up)
    } else {
        None
    }
}

/// `%LINK-3-UPDOWN: Interface GigabitEthernet0/1, changed state to down`; juga Ruijie.
fn cisco(text: &str) -> Option<(LinkState, &str)> {
    let (head, tail) = text.split_once(", changed state to ")?;
    let state = state(tail.strip_prefix("administratively ").unwrap_or(tail))?;
    Some((state, head.rsplit_once("nterface ")?.1.trim()))
}

/// `Interface GigabitEthernet0/0/1 has turned into DOWN state.`
fn huawei(text: &str) -> Option<(LinkState, &str)> {
    let (head, tail) = text
        .split_once(" has turned into ")
        .or_else(|| text.split_once(" has entered the "))?;
    Some((state(tail)?, head.rsplit_once("nterface ")?.1.trim()))
}

/// `SNMP_TRAP_LINK_DOWN: ifIndex 528, ifAdminStatus up(1), ifOperStatus down(2), ifName ge-0/0/1`
fn juniper(text: &str) -> Option<(LinkState, &str)> {
    let state = state(text.split_once("SNMP_TRAP_LINK_")?.1)?;
    let name = text.split_once("ifName ")?.1;
    Some((state, name.split([',', ' ']).next()?))
}

/// `ether1 link down` atau `interface,info sfp-sfpplus2 link up (speed 10G, full duplex)`.
fn mikrotik(text: &str) -> Option<(LinkState, &str)> {
    let mut words = text.split_whitespace();
    let first = words.next()?;
    let (name, next) = match words.next()? {
        "link" => (first, "link"),
        name if first.contains(',') => (name, words.next()?),
        _ => return None,
    };
    let last = words.next()?;
    let exact = last == "down" || last == "up";
    (next == "link" && exact).then_some((state(last)?, name))
}

/// `<ovpn-kantor>: disconnected` atau `ovpn,info <ovpn-kantor>: connected`; juga L2TP, PPPoE, dan lainnya.
fn mikrotik_ppp(text: &str) -> Option<(LinkState, &str)> {
    let start = text.find('<')?;
    // Di depan nama hanya boleh ada topik log.
    let topics = text[..start].trim_end();
    if topics.contains(char::is_whitespace) || !(topics.is_empty() || topics.contains(',')) {
        return None;
    }
    let (name, event) = text[start..].split_once(": ")?;
    let state = match event.trim_end() {
        "connected" => LinkState::Up,
        "disconnected" => LinkState::Down,
        _ => return None,
    };
    name.ends_with('>').then_some((state, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use LinkState::{Down, Up};

    #[test]
    fn known_dialects() {
        for (text, state, name) in [
            (
                "%LINK-3-UPDOWN: Interface GigabitEthernet0/1, changed state to down",
                Down,
                "GigabitEthernet0/1",
            ),
            (
                "%LINK-5-CHANGED: Interface Te1/1, changed state to administratively down",
                Down,
                "Te1/1",
            ),
            (
                "%LINEPROTO-5-UPDOWN: Line protocol on Interface Gi0/2, changed state to up",
                Up,
                "Gi0/2",
            ),
            (
                "%%01IFPDT/4/IF_STATE(l)[1]:Interface GigabitEthernet0/0/1 has turned into DOWN state.",
                Down,
                "GigabitEthernet0/0/1",
            ),
            (
                "%%01IFNET/4/LINK_STATE(l)[2]:The line protocol IP on the interface Vlanif10 has entered the UP state.",
                Up,
                "Vlanif10",
            ),
            (
                "SNMP_TRAP_LINK_DOWN: ifIndex 528, ifAdminStatus up(1), ifOperStatus down(2), ifName ge-0/0/1",
                Down,
                "ge-0/0/1",
            ),
            ("ether1 link down", Down, "ether1"),
            ("<ovpn-SERVER300>: disconnected", Down, "<ovpn-SERVER300>"),
            (
                "l2tp,ppp,info <l2tp-kantor 2>: connected",
                Up,
                "<l2tp-kantor 2>",
            ),
            (
                "interface,info sfp-sfpplus2 link up (speed 10G, full duplex)",
                Up,
                "sfp-sfpplus2",
            ),
        ] {
            assert_eq!(detect(text), Some((state, name)), "{text}");
        }
    }

    #[test]
    fn other_messages_are_not_events() {
        for text in [
            "",
            "link down",
            "user admin logged in",
            "please check link down there",
            "ether1 link downgraded",
            "Interface Gi0/1, changed state to reset",
            "<ovpn-a>: terminating... - peer disconnected",
            "user <admin>: disconnected",
            "<30> x: connected",
            "OSPF neighbor 10.0.0.1 is down",
            ", changed state to down",
        ] {
            assert_eq!(detect(text), None, "{text}");
        }
    }
}
