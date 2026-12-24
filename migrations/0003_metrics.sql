-- Counter64 mencapai 2^64-1, di luar bigint, jadi octets memakai numeric(20,0).
-- Indeks BRIN murah dan mempercepat penghapusan data lama (retensi) berdasarkan waktu.
CREATE TABLE interface_metrics (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    interface_id uuid NOT NULL REFERENCES interfaces (id) ON DELETE CASCADE,
    collected_at timestamptz NOT NULL,
    rx_octets    numeric(20, 0),
    tx_octets    numeric(20, 0),
    rx_bps       bigint CHECK (rx_bps >= 0),
    tx_bps       bigint CHECK (tx_bps >= 0),
    rx_errors    bigint,
    tx_errors    bigint,
    rx_discards  bigint,
    tx_discards  bigint,
    oper_status  smallint
);
CREATE INDEX interface_metrics_interface_time_idx ON interface_metrics (interface_id, collected_at DESC);
CREATE INDEX interface_metrics_time_brin ON interface_metrics USING brin (collected_at);

CREATE TABLE device_metrics (
    id             bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    device_id      uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    collected_at   timestamptz NOT NULL,
    is_reachable   boolean NOT NULL,
    rtt_ms         real CHECK (rtt_ms >= 0),
    sys_uptime_cs  bigint,
    cpu_percent    real CHECK (cpu_percent BETWEEN 0 AND 100),
    memory_percent real CHECK (memory_percent BETWEEN 0 AND 100)
);
CREATE INDEX device_metrics_device_time_idx ON device_metrics (device_id, collected_at DESC);
CREATE INDEX device_metrics_time_brin ON device_metrics USING brin (collected_at);
