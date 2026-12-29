//! The QR code of a phone's pairing address, as rows of modules for the
//! window to draw.

use qrcodegen::{QrCode, QrCodeEcc};

/// The code's rows, "1" a dark module and "0" a light one, without the
/// quiet zone (four modules on each side); `None` when the text is too long.
#[must_use]
pub fn rows(text: &str) -> Option<Vec<String>> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let side = 0..code.size();
    Some(
        side.clone()
            .map(|y| {
                side.clone()
                    .map(|x| if code.get_module(x, y) { '1' } else { '0' })
                    .collect()
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_address_makes_a_square_code_with_its_three_corners() {
        let rows = rows(&format!("http://192.168.100.200:48932/#{}", "a".repeat(32))).unwrap();
        // Version 5 is still easy to scan from a screen.
        assert!((29..=37).contains(&rows.len()), "{}", rows.len());
        assert!(rows.iter().all(|row| row.len() == rows.len()));
        let last = rows.len() - 7;
        for (x, y) in [(0, 0), (last, 0), (0, last)] {
            assert_eq!(&rows[y][x..x + 7], "1111111");
            assert_eq!(&rows[y + 1][x..x + 7], "1000001");
            assert_eq!(&rows[y + 3][x..x + 7], "1011101");
        }
    }
}
