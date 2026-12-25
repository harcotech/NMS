-- Syslog semua perangkat, dipartisi per hari UTC supaya log lama dibuang dengan DROP, bukan DELETE.
-- Tidak ada partisi bawaan: tanpa maintain_device_logs, INSERT gagal secara eksplisit.
CREATE TABLE device_logs (
    id                bigint GENERATED ALWAYS AS IDENTITY,
    -- NULL bila pengirimnya belum terdaftar.
    device_id         uuid REFERENCES devices (id) ON DELETE SET NULL,
    source_ip         inet NOT NULL,
    facility          smallint CHECK (facility BETWEEN 0 AND 23),
    severity          smallint CHECK (severity BETWEEN 0 AND 7),
    hostname          text,
    app_name          text,
    message           text NOT NULL CHECK (length(message) <= 8192),
    -- Menurut jam perangkat, yang bisa salah. Urutan dan retensi memakai received_at.
    source_timestamp  timestamptz,
    received_at       timestamptz NOT NULL DEFAULT now(),
    parsed_event_type text,
    PRIMARY KEY (id, received_at)
) PARTITION BY RANGE (received_at);
CREATE INDEX device_logs_device_time_idx ON device_logs (device_id, received_at DESC);
CREATE INDEX device_logs_severity_time_idx ON device_logs (severity, received_at DESC);
CREATE INDEX device_logs_time_idx ON device_logs (received_at DESC);

-- Siapkan partisi hari ini sampai tujuh hari ke depan, lalu buang yang lebih tua dari retensi.
-- Mengembalikan jumlah partisi yang dibuang.
CREATE FUNCTION maintain_device_logs(retention_days integer) RETURNS integer LANGUAGE plpgsql AS $$
DECLARE
    today   date := (now() AT TIME ZONE 'UTC')::date;
    day     date;
    old     name;
    dropped integer := 0;
BEGIN
    IF retention_days IS NULL OR retention_days < 1 THEN
        RAISE EXCEPTION 'retensi log minimal 1 hari' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    PERFORM pg_advisory_xact_lock(hashtext('maintain_device_logs'));
    FOR ahead IN 0..7 LOOP
        day := today + ahead;
        IF to_regclass('device_logs_' || to_char(day, 'YYYYMMDD')) IS NULL THEN
            EXECUTE format(
                'CREATE TABLE %I PARTITION OF device_logs FOR VALUES FROM (%L) TO (%L)',
                'device_logs_' || to_char(day, 'YYYYMMDD'),
                day::text || ' 00:00:00+00', (day + 1)::text || ' 00:00:00+00');
        END IF;
    END LOOP;
    FOR old IN
        SELECT c.relname FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid
        WHERE i.inhparent = 'device_logs'::regclass
          AND c.relname < 'device_logs_' || to_char(today - retention_days, 'YYYYMMDD')
    LOOP
        EXECUTE format('DROP TABLE %I', old);
        dropped := dropped + 1;
    END LOOP;
    RETURN dropped;
END $$;
