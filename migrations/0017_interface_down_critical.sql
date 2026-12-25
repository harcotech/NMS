-- Interface yang dipantau lalu down harus sampai ke grup, sedangkan kanal bawaan hanya menerima `critical`.
-- Aturan khusus per perangkat dan tingkat yang sudah diubah tidak disentuh.
UPDATE alert_rules SET severity = 'critical'
WHERE device_id IS NULL AND rule_type = 'interface_down' AND severity = 'warning';
