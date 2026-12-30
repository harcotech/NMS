-- CPU, RAM, dan suhu perangkat. Kolom CPU dan RAM di device_metrics sudah ada sejak awal, tetapi baru sekarang diisi.
ALTER TABLE device_metrics ADD COLUMN temperature_c real;

-- Pembacaan terakhir yang berhasil, pada health_at; tidak dikosongkan saat perangkat tidak menjawab.
ALTER TABLE devices
    ADD COLUMN cpu_percent    real,
    ADD COLUMN memory_percent real,
    ADD COLUMN temperature_c  real,
    ADD COLUMN health_at      timestamptz;

-- high_cpu dan high_memory: persen. high_temperature: derajat Celsius di sensor terpanas.
-- Tingkatnya kritis supaya sampai ke grup yang hanya menerima gangguan kritis.
INSERT INTO alert_rules (device_id, rule_type, severity, threshold) VALUES
    (NULL, 'high_cpu', 'critical', 90),
    (NULL, 'high_memory', 'critical', 90),
    (NULL, 'high_temperature', 'critical', 80)
ON CONFLICT DO NOTHING;

-- Batas yang berlaku untuk satu perangkat; NULL berarti tidak diperiksa.
CREATE FUNCTION device_limit(device uuid, rule text) RETURNS double precision
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN enabled THEN threshold END FROM alert_rules
    WHERE rule_type = rule AND (device_id = device OR device_id IS NULL)
    ORDER BY device_id NULLS LAST LIMIT 1
$$;

-- Untuk ditampilkan. Nilai lama disembunyikan, supaya perangkat yang mati atau berhenti melaporkannya tidak
-- tampak seolah-olah baik-baik saja.
CREATE VIEW device_health AS
SELECT d.id AS device_id,
       d.cpu_percent IS NOT NULL OR d.memory_percent IS NOT NULL AS reports_load,
       d.temperature_c IS NOT NULL AS reports_temperature,
       CASE WHEN fresh THEN d.cpu_percent END AS cpu_percent,
       CASE WHEN fresh THEN d.memory_percent END AS memory_percent,
       CASE WHEN fresh THEN d.temperature_c END AS temperature_c,
       device_limit(d.id, 'high_cpu') AS cpu_limit,
       device_limit(d.id, 'high_memory') AS memory_limit,
       device_limit(d.id, 'high_temperature') AS temperature_limit
FROM devices d
CROSS JOIN LATERAL (
    SELECT d.enabled AND d.status = 'up' AND d.health_at
        >= d.last_seen_at - greatest(interval '15 minutes', make_interval(secs => 3 * d.poll_interval_sec)) AS fresh
) f;
