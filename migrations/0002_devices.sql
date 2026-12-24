CREATE TABLE devices (
    id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name                 text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    hostname_or_ip       text NOT NULL CHECK (length(hostname_or_ip) BETWEEN 1 AND 253),
    vendor               text,
    model                text,
    snmp_version         text NOT NULL CHECK (snmp_version IN ('v2c', 'v3')),
    snmp_port            integer NOT NULL DEFAULT 161 CHECK (snmp_port BETWEEN 1 AND 65535),
    poll_interval_sec    integer NOT NULL DEFAULT 60 CHECK (poll_interval_sec BETWEEN 10 AND 86400),
    enabled              boolean NOT NULL DEFAULT true,
    status               text NOT NULL DEFAULT 'unknown' CHECK (status IN ('unknown', 'up', 'down')),
    consecutive_failures integer NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    sys_descr            text,
    sys_object_id        text,
    sys_uptime_cs        bigint,
    sys_name             text,
    sys_location         text,
    sys_contact          text,
    last_polled_at       timestamptz,
    last_seen_at         timestamptz,
    created_at           timestamptz NOT NULL DEFAULT now(),
    updated_at           timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX devices_target_key ON devices (lower(hostname_or_ip), snmp_port);
CREATE TRIGGER devices_updated_at BEFORE UPDATE ON devices
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- Kolom *_enc berisi versi || nonce || ciphertext AES-256-GCM (lihat nms_shared::crypto).
-- Akhiran c pada protokol privacy = perpanjangan kunci Reeder/Cisco; tanpa c = Blumenthal.
CREATE TABLE device_snmp_credentials (
    device_id         uuid PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    community_enc     bytea,
    v3_username       text,
    v3_security_level text CHECK (v3_security_level IN ('noAuthNoPriv', 'authNoPriv', 'authPriv')),
    v3_auth_protocol  text CHECK (v3_auth_protocol IN ('md5', 'sha1', 'sha224', 'sha256', 'sha384', 'sha512')),
    v3_auth_key_enc   bytea,
    v3_priv_protocol  text CHECK (v3_priv_protocol IN ('des', 'aes128', 'aes192', 'aes256', 'aes192c', 'aes256c')),
    v3_priv_key_enc   bytea,
    updated_at        timestamptz NOT NULL DEFAULT now(),
    -- Tepat satu jenis kredensial.
    CHECK ((community_enc IS NULL) <> (v3_username IS NULL)),
    CHECK ((v3_username IS NULL) = (v3_security_level IS NULL)),
    -- Kunci ada persis bila level keamanannya memerlukannya.
    CHECK ((v3_auth_protocol IS NOT NULL) = (coalesce(v3_security_level, '') IN ('authNoPriv', 'authPriv'))),
    CHECK ((v3_auth_key_enc IS NOT NULL) = (v3_auth_protocol IS NOT NULL)),
    CHECK ((v3_priv_protocol IS NOT NULL) = (coalesce(v3_security_level, '') = 'authPriv')),
    CHECK ((v3_priv_key_enc IS NOT NULL) = (v3_priv_protocol IS NOT NULL))
);
CREATE TRIGGER device_snmp_credentials_updated_at BEFORE UPDATE ON device_snmp_credentials
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE interfaces (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id    uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    if_index     integer NOT NULL CHECK (if_index > 0),
    if_name      text,
    if_descr     text,
    if_alias     text,
    mac_address  macaddr,
    speed_bps    bigint CHECK (speed_bps >= 0),
    admin_status smallint,
    oper_status  smallint,
    is_monitored boolean NOT NULL DEFAULT true,
    last_seen_at timestamptz,
    UNIQUE (device_id, if_index)
);
