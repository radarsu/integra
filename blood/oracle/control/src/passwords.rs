//! What is kept of passwords and tokens, as `integra-control` keeps it (`accounts::hash`, `accounts::token_hash`,
//! which the crate keeps to itself: the same calls).
use crate::Failure;
use argon2::password_hash::PasswordVerifier;
use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, Version};

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

pub fn golden() {
    for (password, salt) in [("a good password", *b"0123456789abcdef"), ("", [0; 16]), ("śćężkä 🜁 \0 pass", [0xfe; 16])] {
        let mut hash = [0; 32];
        Argon2::default().hash_password_into(password.as_bytes(), &salt, &mut hash).unwrap();
        println!("password {password:?} {} {}", hex(&salt), hex(&hash));
    }
    for token in ["nope", "", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"] {
        let params = Params::new(Params::MIN_M_COST, 1, 1, Some(32)).unwrap();
        let mut hash = [0; 32];
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        argon.hash_password_into(token.as_bytes(), b"integra session token", &mut hash).unwrap();
        println!("token {token:?} {}", hex(&hash));
    }
}

/// Whether `phc`, a hash Blood made, is `password`'s (its spaces written `_`).
pub fn verify(phc: &str, password: &str) -> Result<(), Failure> {
    let parsed = PasswordHash::new(phc).map_err(|e| e.to_string())?;
    Argon2::default().verify_password(password.replace('_', " ").as_bytes(), &parsed).map_err(|e| e.to_string().into())
}
