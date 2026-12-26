-- Teknisi lapangan: hanya halaman dashboard. Endpoint yang boleh dibaca ada di `auth::technician_may`.
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('admin', 'operator', 'viewer', 'technician'));
