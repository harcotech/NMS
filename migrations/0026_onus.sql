-- ONU pelanggan di OLT. OLT seperti Vsol V1600D mencantumkan tiap ONU sebagai interface (`EPON0/1:3`), sehingga modem
-- pelanggan yang dimatikan memicu alert seperti port putus. ONU sekarang dicatat di sini dan dinilai per PON.
CREATE TABLE onus (
    device_id    uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    pon          text NOT NULL,
    number       integer NOT NULL,
    -- Port PON-nya, bila dikenali.
    interface_id uuid REFERENCES interfaces (id) ON DELETE SET NULL,
    is_online    boolean NOT NULL,
    -- NULL: belum pernah berganti sejak dipantau.
    changed_at   timestamptz,
    -- Terakhir dicantumkan perangkat, online maupun offline.
    seen_at      timestamptz NOT NULL,
    -- Keadaan saat putusnya ONU terakhir dinilai. Tertinggal dari is_online selama OLT baru menyala.
    was_online   boolean NOT NULL,
    dropped_at   timestamptz,
    PRIMARY KEY (device_id, pon, number)
);
CREATE INDEX onus_interface_idx ON onus (interface_id);

-- Jumlah ONU di satu PON yang putus hampir bersamaan.
INSERT INTO alert_rules (device_id, rule_type, severity, threshold)
VALUES (NULL, 'onu_drop', 'critical', 5)
ON CONFLICT DO NOTHING;

-- Baris ONU dari versi sebelumnya. Yang dipakai jalur dibiarkan supaya jalurnya tidak ikut terhapus.
-- Polanya sama dengan `snmp::onu::split`.
DELETE FROM interfaces i
WHERE coalesce(if_name, if_descr) ~* 'pon.*[0-9]:[0-9]+$'
  AND NOT EXISTS (SELECT FROM network_links l WHERE i.id IN (l.a_interface_id, l.b_interface_id));
