-- Pesan yang sudah terkirim ke tiap tujuan, supaya alert tidak dikirim dua kali.
CREATE TABLE alert_notifications (
    alert_id uuid NOT NULL REFERENCES alerts (id) ON DELETE CASCADE,
    chat_id  text NOT NULL,
    kind     text NOT NULL CHECK (kind IN ('raised', 'resolved')),
    sent_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (alert_id, chat_id, kind)
);
