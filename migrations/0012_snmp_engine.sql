-- Identitas SNMPv3 collector, dipakai untuk membalas inform. Harus sama di setiap start, dan boots naik
-- setiap kali proses mulai (RFC 3414). Tepat satu baris.
CREATE TABLE snmp_engine (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    engine_id bytea NOT NULL CHECK (length(engine_id) BETWEEN 5 AND 32),
    boots     integer NOT NULL CHECK (boots >= 1)
);
