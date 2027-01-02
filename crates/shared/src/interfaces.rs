//! Baris interface yang sudah tidak berlaku.

/// Interface `i` yang sudah tidak ada di perangkat (`notPresent`) dan digantikan baris lain bernama sama, seperti
/// PPP dan VPN MikroTik yang mendapat ifIndex baru tiap tersambung, termasuk sesi berakhiran `-1`. Port milik jalur
/// tidak pernah termasuk. API menyembunyikannya, dan worker menghapusnya setelah masa retensi.
#[macro_export]
macro_rules! superseded {
    () => {
        "(i.oper_status IS NOT DISTINCT FROM 6
          AND NOT EXISTS (SELECT FROM network_links l
                          WHERE i.id IN (l.a_interface_id, l.b_interface_id))
          AND EXISTS (SELECT FROM interfaces n
                      WHERE n.device_id = i.device_id AND n.id <> i.id
                        AND lower(coalesce(n.session_name, n.if_name, n.if_descr))
                            = lower(coalesce(i.session_name, i.if_name, i.if_descr))
                        AND (n.oper_status IS DISTINCT FROM 6
                             OR (coalesce(n.last_seen_at, '-infinity'), n.if_index)
                                > (coalesce(i.last_seen_at, '-infinity'), i.if_index))))"
    };
}
