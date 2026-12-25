-- Waktu status port dibaca. Polling lama yang selesai belakangan tidak boleh menimpa hasil verifikasi yang lebih baru.
ALTER TABLE interfaces ADD COLUMN status_read_at timestamptz;

-- Riwayat status jalur, termasuk yang notifikasinya ditahan.
CREATE TABLE network_link_events (
    id      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id uuid NOT NULL REFERENCES network_links (id) ON DELETE CASCADE,
    at      timestamptz NOT NULL,
    status  text NOT NULL CHECK (status IN ('up', 'down', 'degraded', 'unknown')),
    a_state text NOT NULL CHECK (a_state IN ('up', 'down', 'unreachable')),
    b_state text NOT NULL CHECK (b_state IN ('up', 'down', 'unreachable')),
    source  text NOT NULL CHECK (source IN ('trap', 'syslog', 'polling')),
    -- Memulai atau mengakhiri gangguan; dihitung untuk mendeteksi flapping.
    flip    boolean NOT NULL
);
CREATE INDEX network_link_events_link_time_idx ON network_link_events (link_id, at DESC);
