-- Jumlah trafik semua interface yang dipantau, dicatat worker sekali per menit untuk grafik dashboard.
-- Menjumlahkan sampel mentah saat halaman dibuka terlalu berat, dan jam polling tiap perangkat tidak sama.
CREATE TABLE traffic_totals (
    collected_at timestamptz PRIMARY KEY DEFAULT now(),
    rx_bps       bigint NOT NULL CHECK (rx_bps >= 0),
    tx_bps       bigint NOT NULL CHECK (tx_bps >= 0)
);

-- Isi 24 jam terakhir dari sampel yang sudah ada, dengan aturan sampel segar yang sama seperti worker.
INSERT INTO traffic_totals (collected_at, rx_bps, tx_bps)
SELECT t, coalesce(sum(m.rx_bps), 0)::bigint, coalesce(sum(m.tx_bps), 0)::bigint
FROM generate_series(date_trunc('minute', now()) - interval '1 day', date_trunc('minute', now()),
                     interval '1 minute') t
CROSS JOIN (
    SELECT i.id, make_interval(secs => 2 * d.poll_interval_sec + 60) AS fresh
    FROM interfaces i JOIN devices d ON d.id = i.device_id
    WHERE i.is_monitored AND d.enabled
) p
CROSS JOIN LATERAL (
    SELECT rx_bps, tx_bps FROM interface_metrics
    WHERE interface_id = p.id AND collected_at <= t AND collected_at > t - p.fresh
    ORDER BY collected_at DESC LIMIT 1
) m
GROUP BY t
HAVING count(m.rx_bps) + count(m.tx_bps) > 0;
