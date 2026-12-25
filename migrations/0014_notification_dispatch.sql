-- Kanal dari .env disamakan dengan .env tiap worker start, jadi tidak diubah lewat API.
ALTER TABLE notification_channels ADD COLUMN from_env boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX notification_channels_env_key ON notification_channels (provider, target) WHERE from_env;

-- Hasil pemeriksaan berkala ke gateway, mis. sesi WhatsApp yang keluar.
CREATE TABLE notification_channel_health (
    channel_id uuid PRIMARY KEY REFERENCES notification_channels (id) ON DELETE CASCADE,
    ok         boolean NOT NULL,
    detail     text,
    checked_at timestamptz NOT NULL DEFAULT now()
);
