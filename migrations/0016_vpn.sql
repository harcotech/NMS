-- Server WireGuard. Selalu satu baris; dibuat saat pertama kali dibutuhkan.
CREATE TABLE vpn_server (
    singleton       boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    public_key      text NOT NULL CHECK (length(public_key) = 44),
    private_key_enc bytea NOT NULL,
    -- Port publik; ditulis vpn-gateway dari VPN_PORT.
    listen_port     integer NOT NULL DEFAULT 51820 CHECK (listen_port BETWEEN 1 AND 65535),
    tunnel_cidr     cidr NOT NULL DEFAULT '10.99.10.0/24',
    server_ip       inet NOT NULL DEFAULT '10.99.10.1',
    -- Alamat publik yang dihubungi site.
    endpoint_host   text CHECK (length(endpoint_host) BETWEEN 1 AND 253),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (server_ip << tunnel_cidr)
);
CREATE TRIGGER vpn_server_updated_at BEFORE UPDATE ON vpn_server
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE vpn_peers (
    id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name                   text NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
    public_key             text NOT NULL CHECK (length(public_key) = 44),
    -- Hanya untuk export config. Dihapus begitu site tersambung, dan kosong bila site membuat kuncinya sendiri.
    client_private_key_enc bytea,
    preshared_key_enc      bytea NOT NULL,
    tunnel_ip              inet NOT NULL CHECK (family(tunnel_ip) = 4 AND masklen(tunnel_ip) = 32),
    allowed_subnets        cidr[] NOT NULL DEFAULT '{}' CHECK (cardinality(allowed_subnets) <= 32),
    enabled                boolean NOT NULL DEFAULT true,
    last_handshake_at      timestamptz,
    -- Dari sudut pandang server, sejak vpn-gateway terakhir menyala.
    rx_bytes               bigint NOT NULL DEFAULT 0,
    tx_bytes               bigint NOT NULL DEFAULT 0,
    config_exported_at     timestamptz,
    config_exported_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at             timestamptz NOT NULL DEFAULT now(),
    updated_at             timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX vpn_peers_name_key ON vpn_peers (lower(name));
CREATE UNIQUE INDEX vpn_peers_public_key_key ON vpn_peers (public_key);
CREATE UNIQUE INDEX vpn_peers_tunnel_ip_key ON vpn_peers (tunnel_ip);
-- Statistik dari vpn-gateway tidak dihitung sebagai perubahan.
CREATE TRIGGER vpn_peers_updated_at
    BEFORE UPDATE OF name, public_key, allowed_subnets, enabled ON vpn_peers
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- Uji SNMP ke perangkat di balik VPN dijalankan worker, karena container api tidak masuk ke jaringan itu.
CREATE TABLE snmp_tests (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id    uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    requested_at timestamptz NOT NULL DEFAULT now(),
    claimed      boolean NOT NULL DEFAULT false,
    result_json  jsonb
);
