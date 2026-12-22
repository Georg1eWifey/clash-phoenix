use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose};
use minisign_verify::{PublicKey, Signature};

/// Parses a minisign public key from either:
/// - a base64-encoded two-line `.pub` file,
/// - a plain-text two-line `.pub` file, or
/// - a raw base64 public key line (`RW...`).
pub(super) fn parse_public_key(raw: &str) -> Result<PublicKey> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "updater public key is empty");

    let decoded = decode_pubkey_file_text(trimmed);
    let key_line = decoded
        .as_deref()
        .or_else(|| extract_pubkey_line(trimmed))
        .unwrap_or(trimmed);

    PublicKey::from_base64(key_line).map_err(|e| anyhow::anyhow!("invalid minisign public key: {e}"))
}

fn decode_pubkey_file_text(trimmed: &str) -> Option<String> {
    let compact: String = trimmed.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = general_purpose::STANDARD.decode(&compact).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    extract_pubkey_line(&text).map(str::to_owned)
}

fn extract_pubkey_line(text: &str) -> Option<&str> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next()?;
    let second = lines.next()?;
    if first.starts_with("untrusted comment:") && lines.next().is_none() {
        Some(second)
    } else {
        None
    }
}

/// Parses a minisign signature from either raw four-line minisign text or
/// a base64-encoded `.sig` payload.
pub(super) fn parse_signature(raw: &str) -> Result<Signature> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "update signature is empty");

    if let Ok(sig) = Signature::decode(trimmed) {
        return Ok(sig);
    }

    let compact: String = trimmed.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let decoded_bytes = general_purpose::STANDARD
        .decode(&compact)
        .context("failed to base64-decode update signature")?;
    let decoded_text = String::from_utf8(decoded_bytes).context("decoded update signature is not valid UTF-8")?;
    Signature::decode(&decoded_text).map_err(|e| anyhow::anyhow!("invalid minisign signature: {e}"))
}

/// Verifies `data` against a minisign `signature` using the pinned `pubkey`.
pub(super) fn verify_signature(pubkey: &str, signature: &str, data: &[u8]) -> Result<()> {
    let key = parse_public_key(pubkey)?;
    let sig = parse_signature(signature)?;
    // Allow legacy non-prehashed signatures alongside prehashed ones.
    key.verify(data, &sig, true)
        .map_err(|e| anyhow::anyhow!("update signature verification failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::super::UPDATER_PUBKEY;
    use super::{parse_public_key, verify_signature};
    use anyhow::Result;
    use base64::{Engine as _, engine::general_purpose};

    const TEST_PUBKEY_RAW: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_PUBKEY_FILE: &str = "untrusted comment: minisign public key: E7620F1842B4E81F\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n";
    const TEST_SIGNATURE_RAW: &str = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==\n";

    #[test]
    fn configured_updater_pubkey_parses() -> Result<()> {
        if !UPDATER_PUBKEY.is_empty() {
            parse_public_key(UPDATER_PUBKEY)?;
        }
        Ok(())
    }

    #[test]
    fn verifies_raw_and_base64_encoded_signatures_and_pubkeys() -> Result<()> {
        let encoded_pubkey = general_purpose::STANDARD.encode(TEST_PUBKEY_FILE);
        let encoded_sig = general_purpose::STANDARD.encode(TEST_SIGNATURE_RAW);

        verify_signature(TEST_PUBKEY_RAW, TEST_SIGNATURE_RAW, b"test")?;
        verify_signature(TEST_PUBKEY_FILE, TEST_SIGNATURE_RAW, b"test")?;
        verify_signature(&encoded_pubkey, &encoded_sig, b"test")?;
        Ok(())
    }

    #[test]
    fn rejects_tampered_payload_wrong_key_and_empty_signature() {
        assert!(verify_signature(TEST_PUBKEY_RAW, TEST_SIGNATURE_RAW, b"tampered").is_err());
        assert!(verify_signature(UPDATER_PUBKEY, TEST_SIGNATURE_RAW, b"test").is_err());
        assert!(verify_signature(TEST_PUBKEY_RAW, "", b"test").is_err());
        assert!(verify_signature(TEST_PUBKEY_RAW, "not-a-signature", b"test").is_err());
    }
}
