-- Layanan yang diperiksa langsung dari server NMS: website, port TCP, dan ping.
CREATE TABLE services (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name            text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    kind            text NOT NULL CHECK (kind IN ('http', 'tcp', 'ping')),
    -- URL lengkap untuk http; nama host atau alamat IP untuk tcp dan ping.
    target          text NOT NULL CHECK (length(target) BETWEEN 1 AND 2048),
    port            integer CHECK (port BETWEEN 1 AND 65535),
    -- Teks yang harus ada di halaman.
    keyword         text CHECK (length(keyword) BETWEEN 1 AND 255),
    -- Kosong berarti 200 sampai 299.
    expected_status integer CHECK (expected_status BETWEEN 200 AND 599),
    ignore_tls      boolean NOT NULL DEFAULT false,
    interval_sec    integer NOT NULL DEFAULT 60 CHECK (interval_sec BETWEEN 20 AND 86400),
    timeout_sec     integer NOT NULL DEFAULT 10 CHECK (timeout_sec BETWEEN 1 AND 60),
    -- Pemeriksaan ulang sebelum layanan yang tadinya up dinyatakan down.
    retries         integer NOT NULL DEFAULT 1 CHECK (retries BETWEEN 0 AND 5),
    enabled         boolean NOT NULL DEFAULT true,
    status          text NOT NULL DEFAULT 'unknown' CHECK (status IN ('unknown', 'up', 'down')),
    status_since    timestamptz,
    last_checked_at timestamptz,
    last_latency_ms double precision,
    last_error      text,
    cert_expires_at timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK ((kind = 'tcp') = (port IS NOT NULL)),
    CHECK (kind = 'http' OR (keyword IS NULL AND expected_status IS NULL AND NOT ignore_tls))
);
CREATE UNIQUE INDEX services_name_key ON services (lower(name));

-- Satu baris per pemeriksaan, sesudah pemeriksaan ulangnya.
CREATE TABLE service_checks (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    service_id uuid NOT NULL REFERENCES services (id) ON DELETE CASCADE,
    checked_at timestamptz NOT NULL,
    ok         boolean NOT NULL,
    -- Kosong bila gagal.
    latency_ms double precision,
    error      text
);
CREATE INDEX service_checks_service_time_idx ON service_checks (service_id, checked_at DESC);
CREATE INDEX service_checks_time_idx ON service_checks (checked_at);

-- Jumlah per jam, supaya uptime berhari-hari tidak dihitung dari seluruh pemeriksaan.
CREATE TABLE service_hours (
    service_id uuid NOT NULL REFERENCES services (id) ON DELETE CASCADE,
    hour       timestamptz NOT NULL,
    checks     integer NOT NULL,
    failures   integer NOT NULL,
    PRIMARY KEY (service_id, hour)
);

-- Alert berasal dari perangkat atau dari layanan, tidak pernah keduanya.
ALTER TABLE alerts
    ALTER COLUMN device_id DROP NOT NULL,
    ADD COLUMN service_id uuid REFERENCES services (id) ON DELETE CASCADE,
    ADD CONSTRAINT alerts_source_check CHECK (num_nonnulls(device_id, service_id) = 1);
CREATE INDEX alerts_service_time_idx ON alerts (service_id, triggered_at DESC) WHERE service_id IS NOT NULL;
