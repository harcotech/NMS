-- Format bawaan RouterOS menulis tingkat log sebagai topik di awal pesan (`system,error,critical login failure`).
-- Collector kini membacanya; log yang sudah tersimpan disesuaikan supaya filter tingkat berlaku juga untuknya.
UPDATE device_logs SET severity = CASE
    WHEN 'critical' = ANY (topics) THEN 2
    WHEN 'error' = ANY (topics) THEN 3
    WHEN 'warning' = ANY (topics) THEN 4
    WHEN 'info' = ANY (topics) THEN 6
    WHEN 'debug' = ANY (topics) THEN 7
END
FROM (SELECT id AS log_id, received_at AS log_at, string_to_array(split_part(message, ' ', 1), ',') AS topics
      FROM device_logs
      WHERE severity IS NULL AND message ~ '^[a-z0-9-]+(,[a-z0-9-]+)+ ') AS found
WHERE id = log_id AND received_at = log_at;
