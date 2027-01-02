-- Error (paket rusak) dan discard (paket dibuang) dinilai terpisah, dalam persen paket di arah yang sama. Batas
-- lama, 60 kejadian per menit untuk semua port, selalu terlampaui di port yang ramai.
INSERT INTO alert_rules (device_id, rule_type, severity, threshold, enabled)
SELECT device_id, 'interface_discards', severity, 1, enabled
FROM alert_rules WHERE rule_type = 'interface_errors'
ON CONFLICT DO NOTHING;

-- Jaringan yang sehat hampir tidak pernah merusak paket, jadi batasnya jauh lebih kecil.
UPDATE alert_rules SET threshold = 0.01 WHERE rule_type = 'interface_errors';
