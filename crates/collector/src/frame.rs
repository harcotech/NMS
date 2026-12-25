//! Pemisah pesan syslog di TCP (RFC 6587): `PANJANG PESAN`, atau satu pesan per baris.

use crate::syslog::MAX_MESSAGE;

const MAX_DIGITS: usize = 5;

#[derive(Default)]
pub struct Frames {
    buffer: Vec<u8>,
    /// Sisa baris yang terlalu panjang sedang dibuang.
    skipping: bool,
}

/// Klien mengirim panjang yang tidak masuk akal; batas pesan berikutnya tidak bisa diketahui.
#[derive(Debug, PartialEq, Eq)]
pub struct Desync;

impl Frames {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// `None` berarti butuh data lagi. Isi buffer tidak pernah lebih dari satu pesan ditambah satu `push`.
    pub fn take(&mut self) -> Result<Option<Vec<u8>>, Desync> {
        if self.skipping {
            match self.buffer.iter().position(|b| *b == b'\n') {
                Some(end) => {
                    self.buffer.drain(..=end);
                    self.skipping = false;
                }
                None => {
                    self.buffer.clear();
                    return Ok(None);
                }
            }
        }
        let digits = self
            .buffer
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits > 0 {
            match self.buffer.get(digits) {
                None if digits <= MAX_DIGITS => return Ok(None),
                // `123 <PRI>`; baris biasa yang diawali angka tidak punya `<` di sana.
                Some(b' ') => match self.buffer.get(digits + 1) {
                    None => return Ok(None),
                    Some(b'<') => return self.counted(digits),
                    Some(_) => {}
                },
                _ => {}
            }
        }
        if let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buffer.drain(..=end).collect();
            line.truncate(MAX_MESSAGE);
            return Ok(Some(line));
        }
        if self.buffer.len() > MAX_MESSAGE {
            let mut line = std::mem::take(&mut self.buffer);
            line.truncate(MAX_MESSAGE);
            self.skipping = true;
            return Ok(Some(line));
        }
        Ok(None)
    }

    fn counted(&mut self, digits: usize) -> Result<Option<Vec<u8>>, Desync> {
        let length = self
            .buffer
            .get(..digits)
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| d.parse::<usize>().ok())
            .filter(|n| (1..=65_536).contains(n))
            .ok_or(Desync)?;
        let start = digits + 1;
        if self.buffer.len() < start + length {
            return Ok(None);
        }
        let message = self.buffer.drain(..start + length).skip(start).collect();
        Ok(Some(message))
    }

    /// Pesan terakhir tanpa baris baru saat koneksi ditutup.
    pub fn finish(self) -> Option<Vec<u8>> {
        (!self.skipping && !self.buffer.is_empty()).then_some(self.buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beri data sepotong demi sepotong.
    fn split(input: &[u8], chunk: usize) -> Result<Vec<Vec<u8>>, Desync> {
        let mut frames = Frames::default();
        let mut found = Vec::new();
        for part in input.chunks(chunk) {
            frames.push(part);
            while let Some(frame) = frames.take()? {
                found.push(frame);
            }
        }
        found.extend(frames.finish());
        Ok(found)
    }

    #[test]
    fn both_framings_survive_any_split() -> Result<(), Desync> {
        for chunk in [1, 2, 7, 100] {
            assert_eq!(
                split(b"5 <1>ab6 <2>c\nd<3>baris\n12 angka biasa\n<4>akhir", chunk)?,
                [
                    b"<1>ab".to_vec(),
                    b"<2>c\nd".to_vec(),
                    b"<3>baris\n".to_vec(),
                    b"12 angka biasa\n".to_vec(),
                    b"<4>akhir".to_vec(),
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn oversized_input_is_bounded() -> Result<(), Desync> {
        let mut input = vec![b'x'; MAX_MESSAGE * 3];
        input.extend_from_slice(b"\n<1>berikut\n");
        let found = split(&input, 1000)?;
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].len(), MAX_MESSAGE);
        assert_eq!(found[1], b"<1>berikut\n");
        assert_eq!(split(b"99999 <1>x", 4), Err(Desync));
        assert_eq!(split(b"0 <1>x", 4), Err(Desync));
        Ok(())
    }
}
