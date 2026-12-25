-- Pencarian teks log memakai indeks, bukan membaca seluruh isi log. Berlaku juga untuk partisi baru.
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE INDEX device_logs_message_trgm_idx ON device_logs USING gin (message gin_trgm_ops);

-- Daftar alert tanpa filter status.
CREATE INDEX alerts_time_idx ON alerts (triggered_at DESC, id);
