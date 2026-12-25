-- *_enc: AES-256-GCM dengan konteks "{id}:base_url" dan "{id}:secret" (lihat nms_shared::crypto).
CREATE TABLE notification_channels (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name         text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    provider     text NOT NULL CHECK (provider IN ('waha', 'evolution', 'fonnte', 'wablas', 'telegram')),
    base_url_enc bytea,
    -- Sesi WAHA atau instance Evolution API.
    session      text,
    -- ID grup WhatsApp atau chat Telegram.
    target       text NOT NULL CHECK (length(target) BETWEEN 1 AND 128),
    secret_enc   bytea,
    min_severity text NOT NULL DEFAULT 'critical' CHECK (min_severity IN ('info', 'warning', 'critical')),
    -- Hanya dipakai saat kanal utama gagal.
    is_fallback  boolean NOT NULL DEFAULT false,
    enabled      boolean NOT NULL DEFAULT true,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    -- Yang dipasang sendiri harus punya alamat.
    CHECK (provider NOT IN ('waha', 'evolution') OR base_url_enc IS NOT NULL)
);
CREATE UNIQUE INDEX notification_channels_name_key ON notification_channels (lower(name));
CREATE TRIGGER notification_channels_updated_at BEFORE UPDATE ON notification_channels
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- Ditulis dalam transaksi yang sama dengan alert. failed: menunggu dicoba lagi; dead: menyerah.
CREATE TABLE notification_outbox (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    channel_id    uuid NOT NULL REFERENCES notification_channels (id) ON DELETE CASCADE,
    alert_id      uuid REFERENCES alerts (id) ON DELETE SET NULL,
    -- Kejadian yang sama tidak masuk antrean dua kali untuk kanal yang sama.
    dedup_key     text NOT NULL,
    payload_json  jsonb NOT NULL,
    status        text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sent', 'failed', 'dead')),
    attempts      integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_retry_at timestamptz NOT NULL DEFAULT now(),
    last_error    text,
    created_at    timestamptz NOT NULL DEFAULT now(),
    sent_at       timestamptz,
    UNIQUE (channel_id, dedup_key),
    CHECK ((status = 'sent') = (sent_at IS NOT NULL))
);
CREATE INDEX notification_outbox_due_idx ON notification_outbox (next_retry_at)
    WHERE status IN ('pending', 'failed');
CREATE INDEX notification_outbox_created_idx ON notification_outbox (created_at DESC);
CREATE INDEX notification_outbox_alert_idx ON notification_outbox (alert_id);
