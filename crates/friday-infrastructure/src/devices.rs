//! What pairing a device needs: random codes and tokens, their hashes, and a picture of an address.

use anyhow::{Result, anyhow};
use friday_application::devices::Credentials;
use friday_domain::devices::{Pairing, TokenHash};
use qrcode::{Color, EcLevel, QrCode};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// From the operating system's own source of randomness.
pub struct OsCredentials;

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|err| anyhow!("no random numbers: {err}"))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Credentials for OsCredentials {
    fn code(&self) -> Result<String> {
        const LETTERS: usize = Pairing::ALPHABET.len();
        // Bytes past the last multiple would make the first letters likelier.
        const FAIR: usize = 256 - 256 % LETTERS;
        let mut code = String::new();
        while code.len() < Pairing::LENGTH {
            let byte = usize::from(random::<1>()?[0]);
            if byte < FAIR {
                code.push(char::from(Pairing::ALPHABET[byte % LETTERS]));
            }
        }
        Ok(code)
    }

    /// 256 bits. Nobody can guess one, so a fast hash is enough to keep it safe.
    fn token(&self) -> Result<String> {
        Ok(hex(&random::<32>()?))
    }

    fn hash(&self, token: &str) -> TokenHash {
        TokenHash(hex(&Sha256::digest(token.as_bytes())))
    }

    fn are_same(&self, a: &str, b: &str) -> bool {
        a.as_bytes().ct_eq(b.as_bytes()).into()
    }
}

/// A QR code of `text`: rows of `1` for dark and `0` for light, without the margin.
pub fn qr(text: &str) -> Result<Vec<String>> {
    let code = QrCode::with_error_correction_level(text, EcLevel::M)
        .map_err(|err| anyhow!("couldn't draw the address: {err}"))?;
    let digit = |color: &Color| if *color == Color::Dark { '1' } else { '0' };
    Ok(code
        .to_colors()
        .chunks(code.width())
        .map(|row| row.iter().map(digit).collect())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_tokens_are_random_and_only_their_hash_is_kept() {
        let (code, token) = (OsCredentials.code().unwrap(), OsCredentials.token().unwrap());
        assert_eq!(code.len(), Pairing::LENGTH);
        assert!(code.bytes().all(|byte| Pairing::ALPHABET.contains(&byte)));
        assert_ne!(code, OsCredentials.code().unwrap());
        assert_eq!(token.len(), 64);
        assert_ne!(token, OsCredentials.token().unwrap());
        // From the examples of FIPS 180-4.
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(OsCredentials.hash("abc").0, hash);
        assert!(OsCredentials.are_same("abc", "abc"));
        assert!(!OsCredentials.are_same("abc", "abd"));
        assert!(!OsCredentials.are_same("abc", "ab"));
    }

    #[test]
    fn an_address_becomes_a_square() {
        let rows = qr("https://mac.tail1234.ts.net").unwrap();
        assert!(rows.iter().all(|row| row.len() == rows.len()));
        assert!(rows[0].starts_with("1111111"), "a corner mark");
    }
}
