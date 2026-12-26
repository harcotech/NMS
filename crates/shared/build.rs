//! `sqlx::migrate!` hanya melacak file migrasi yang sudah ada saat kompilasi. Tanpa ini, migrasi baru tidak
//! ikut tertanam bila tidak ada kode crate ini yang berubah, misalnya pada build Docker yang memakai cache.

fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
