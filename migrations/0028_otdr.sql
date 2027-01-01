-- Port MikroTik yang dimatikan sementara supaya jalurnya aman diukur dengan OTDR.
--
-- Akun tulisnya terpisah dari akun baca perangkat dan hanya bisa menjalankan skrip yang dipasang admin di routernya.
CREATE TABLE otdr_devices (
    device_id    uuid PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    auth_key_enc bytea NOT NULL,
    priv_key_enc bytea NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);

-- Port yang boleh dimatikan.
CREATE TABLE otdr_ports (
    interface_id uuid PRIMARY KEY REFERENCES interfaces (id) ON DELETE CASCADE
);

CREATE TABLE otdr_cuts (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    interface_id uuid NOT NULL REFERENCES interfaces (id) ON DELETE CASCADE,
    started_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Perintah yang menunggu worker; kosong bila sudah dikerjakan.
    command      text CHECK (command IN ('off', 'on')),
    commanded_by uuid REFERENCES users (id) ON DELETE SET NULL,
    commanded_at timestamptz NOT NULL DEFAULT now(),
    claimed      boolean NOT NULL DEFAULT false,
    off_at       timestamptz,
    -- Saat RouterOS menyalakannya lagi.
    ends_at      timestamptz,
    -- Perangkat tidak menjawab lagi setelah perintah dikirim.
    unconfirmed  boolean NOT NULL DEFAULT false,
    -- Batas maintenance jalur yang dipasang untuk ini, supaya maintenance buatan pengguna tidak ikut diakhiri.
    muted_until  timestamptz,
    ended_at     timestamptz,
    error        text,
    CHECK ((off_at IS NULL) = (ends_at IS NULL))
);
-- Satu port hanya punya satu pengukuran yang berjalan.
CREATE UNIQUE INDEX otdr_cuts_active_key ON otdr_cuts (interface_id) WHERE ended_at IS NULL;
CREATE INDEX otdr_cuts_interface_idx ON otdr_cuts (interface_id);
