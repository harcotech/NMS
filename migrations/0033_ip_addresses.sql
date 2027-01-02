-- Dokumentasi alamat IP. Jaringan tidak boleh saling tumpang tindih, jadi tiap alamat milik satu jaringan saja.
-- Yang lebih besar dari /24 dicatat per /24, supaya petanya tetap bisa dibaca.
CREATE TABLE ip_networks (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    cidr       cidr NOT NULL CHECK (family(cidr) = 4 AND masklen(cidr) BETWEEN 24 AND 30),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    notes      text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ip_networks_no_overlap EXCLUDE USING gist (cidr inet_ops WITH &&)
);
CREATE TRIGGER ip_networks_updated_at BEFORE UPDATE ON ip_networks
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- Catatan yang ditulis pengguna. Untuk perangkat yang dipantau NMS, hanya `notes` yang dipakai.
CREATE TABLE ip_addresses (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    network_id uuid NOT NULL REFERENCES ip_networks (id),
    address    inet NOT NULL CHECK (family(address) = 4 AND masklen(address) = 32),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    kind       text CHECK (length(kind) BETWEEN 1 AND 64),
    pop_id     uuid REFERENCES pops (id) ON DELETE SET NULL,
    notes      text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ip_addresses_address_key UNIQUE (address)
);
CREATE INDEX ip_addresses_network_idx ON ip_addresses (network_id);
CREATE INDEX ip_addresses_pop_idx ON ip_addresses (pop_id);
CREATE TRIGGER ip_addresses_updated_at BEFORE UPDATE ON ip_addresses
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- Alamat milik perangkat yang dipantau, selain yang dipakai NMS untuk menghubunginya.
CREATE TABLE device_addresses (
    device_id uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    address   inet NOT NULL,
    PRIMARY KEY (device_id, address)
);

-- Alamat yang terlihat aktif di tabel ARP perangkat.
CREATE TABLE ip_sightings (
    device_id uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    address   inet NOT NULL,
    mac       macaddr NOT NULL,
    seen_at   timestamptz NOT NULL,
    PRIMARY KEY (device_id, address)
);

-- Jaringan yang sudah dikenal dari menu VPN, supaya petanya langsung terisi.
INSERT INTO ip_networks (cidr, name)
SELECT known.cidr, known.name
FROM (SELECT tunnel_cidr AS cidr, 'VPN NMS' AS name FROM vpn_server
      UNION ALL
      SELECT unnest(allowed_subnets), name FROM vpn_peers) known
WHERE family(known.cidr) = 4 AND masklen(known.cidr) BETWEEN 24 AND 30
ORDER BY known.cidr
ON CONFLICT DO NOTHING;
-- Server NMS tidak memantau dirinya sendiri, jadi alamatnya dicatat supaya tidak tampak kosong.
INSERT INTO ip_addresses (network_id, address, name, kind)
SELECT n.id, host(s.server_ip)::inet, 'Server NMS', 'Server'
FROM vpn_server s JOIN ip_networks n ON s.server_ip << n.cidr;
