-- Fitur mematikan port untuk OTDR dihapus, termasuk kata sandi akun tulisnya.
-- Port yang masih mati dinyalakan lagi oleh RouterOS sendiri, dan maintenance jalurnya berakhir pada waktunya.
DROP TABLE otdr_cuts, otdr_ports, otdr_devices;
