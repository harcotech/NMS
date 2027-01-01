-- Login SSH NMS di switch, untuk mematikan dan menyalakan port yang dipilih admin.
CREATE TABLE device_ssh (
    device_id         uuid PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    username          text NOT NULL,
    password_enc      bytea NOT NULL,
    -- Kunci host dari login pertama. Bila perangkat menunjukkan kunci lain, NMS menolak masuk.
    host_key          text,
    -- Uji login terakhir, dikerjakan worker; `tested_at` kosong selama belum dijawab.
    test_requested_at timestamptz,
    tested_at         timestamptz,
    test_error        text
);

-- Port yang boleh dimatikan dari NMS.
CREATE TABLE controlled_ports (
    interface_id uuid PRIMARY KEY REFERENCES interfaces (id) ON DELETE CASCADE
);

CREATE TABLE port_cuts (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    interface_id uuid NOT NULL REFERENCES interfaces (id) ON DELETE CASCADE,
    started_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Perintah yang menunggu worker; kosong bila sudah dikerjakan.
    command      text CHECK (command IN ('off', 'on')),
    commanded_by uuid REFERENCES users (id) ON DELETE SET NULL,
    commanded_at timestamptz NOT NULL DEFAULT now(),
    claimed      boolean NOT NULL DEFAULT false,
    off_at       timestamptz,
    -- Saat port menyala lagi sendiri.
    ends_at      timestamptz,
    -- Perangkat tidak menjawab lagi setelah perintah dikirim.
    unconfirmed  boolean NOT NULL DEFAULT false,
    -- Batas maintenance jalur yang dipasang untuk ini, supaya maintenance buatan pengguna tidak ikut diakhiri.
    muted_until  timestamptz,
    ended_at     timestamptz,
    error        text,
    CHECK ((off_at IS NULL) = (ends_at IS NULL))
);
-- Satu port hanya dimatikan sekali pada satu waktu.
CREATE UNIQUE INDEX port_cuts_active_key ON port_cuts (interface_id) WHERE ended_at IS NULL;
CREATE INDEX port_cuts_interface_idx ON port_cuts (interface_id);
