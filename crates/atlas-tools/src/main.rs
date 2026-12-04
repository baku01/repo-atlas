//! `atlas-sign sign <file>`   — signs `<file>` with the Ed25519 seed in `$ATLAS_SIGNING_KEY`
//!                              (base64, 32 bytes) and writes the base64 signature to `<file>.sig`.
//! `atlas-sign verify <file> <sig-file> <public-key-b64>` — checks a signature.
//! `atlas-sign public`        — prints the public key (base64) for the seed in `$ATLAS_SIGNING_KEY`.

use std::process::ExitCode;

use ed25519_dalek::{Signer, SigningKey};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn signing_key() -> Result<SigningKey, String> {
    let text = std::env::var("ATLAS_SIGNING_KEY")
        .map_err(|_| "ATLAS_SIGNING_KEY is not set".to_string())?;
    let bytes = atlas_core::update::decode_base64(text.trim())
        .ok_or_else(|| "ATLAS_SIGNING_KEY is not valid base64".to_string())?;
    let seed = <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| "ATLAS_SIGNING_KEY must decode to exactly 32 bytes".to_string())?;
    Ok(SigningKey::from_bytes(&seed))
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("sign") => {
            let path = args.get(1).ok_or("usage: atlas-sign sign <file>")?;
            let data = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let signature = signing_key()?.sign(&data);
            let out = format!("{path}.sig");
            std::fs::write(&out, encode_base64(&signature.to_bytes()))
                .map_err(|e| format!("cannot write {out}: {e}"))?;
            println!("signed {path} -> {out}");
            Ok(())
        }
        Some("verify") => {
            let (Some(path), Some(sig), Some(key)) = (args.get(1), args.get(2), args.get(3)) else {
                return Err("usage: atlas-sign verify <file> <sig-file> <public-key-b64>".into());
            };
            let data = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let signature =
                std::fs::read_to_string(sig).map_err(|e| format!("cannot read {sig}: {e}"))?;
            let key = atlas_core::update::decode_base64(key.trim())
                .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
                .ok_or("public key must be 32 bytes of base64")?;
            atlas_core::update::verify_signature(&data, &signature, &key)
                .map_err(|e| e.to_string())?;
            println!("signature OK");
            Ok(())
        }
        Some("public") => {
            println!(
                "{}",
                encode_base64(signing_key()?.verifying_key().as_bytes())
            );
            Ok(())
        }
        _ => Err("usage: atlas-sign <sign|verify|public> …".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_with_core_decoder() {
        for sample in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"abcd",
            &[0u8, 255, 128, 7, 9],
        ] {
            let encoded = encode_base64(sample);
            assert_eq!(
                atlas_core::update::decode_base64(&encoded),
                Some(sample.to_vec())
            );
        }
    }

    #[test]
    fn sign_then_verify_through_core() {
        let key = SigningKey::from_bytes(&[9u8; 32]);
        let message = b"abc123  repo-atlas-v1.zip\n";
        let signature = encode_base64(&key.sign(message).to_bytes());
        let public = key.verifying_key().to_bytes();
        assert!(atlas_core::update::verify_signature(message, &signature, &public).is_ok());
        assert!(atlas_core::update::verify_signature(b"tampered", &signature, &public).is_err());
    }
}
