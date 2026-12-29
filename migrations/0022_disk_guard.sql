-- Alert tentang server NMS sendiri tidak punya perangkat maupun layanan.
ALTER TABLE alerts
    DROP CONSTRAINT alerts_source_check,
    ADD CONSTRAINT alerts_source_check CHECK (
        num_nonnulls(device_id, service_id)
            = CASE WHEN rule_type IN ('disk_space', 'backup') THEN 0 ELSE 1 END);

-- Buang hari tertua sampai ukuran log, termasuk indeksnya, tidak melebihi batas. Hari ini tidak pernah dibuang,
-- jadi `used` bisa tetap di atas batas; collector yang lalu membatasi log yang masuk.
CREATE FUNCTION limit_device_logs(max_bytes bigint, OUT dropped integer, OUT used bigint) LANGUAGE plpgsql AS $$
DECLARE
    today name := 'device_logs_' || to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD');
    old   name;
BEGIN
    IF max_bytes IS NULL OR max_bytes < 1 THEN
        RAISE EXCEPTION 'batas ukuran log harus positif' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    PERFORM pg_advisory_xact_lock(hashtext('maintain_device_logs'));
    dropped := 0;
    LOOP
        SELECT coalesce(sum(pg_total_relation_size(i.inhrelid)), 0)::bigint,
               min(c.relname::text) FILTER (WHERE c.relname < today)
        INTO used, old
        FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid
        WHERE i.inhparent = 'device_logs'::regclass;
        EXIT WHEN used <= max_bytes OR old IS NULL;
        EXECUTE format('DROP TABLE %I', old);
        dropped := dropped + 1;
    END LOOP;
END $$;
