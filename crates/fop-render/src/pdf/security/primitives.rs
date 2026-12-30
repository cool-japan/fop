//! Ciphers and hashes of the standard security handler

use aes::cipher::KeyIvInit;
use aes::{Aes128, Aes256};
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt};
use fop_types::{FopError, Result};
use md5::Md5;
use sha2::{Digest as _, Sha256, Sha384, Sha512};

/// Size of an AES block and of its initialisation vector
pub(super) const BLOCK: usize = 16;

/// Fill an array from the entropy source of the operating system
pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| {
        FopError::Generic(format!(
            "no random numbers for the encryption of the PDF: {e}"
        ))
    })?;
    Ok(bytes)
}

/// MD5 of the concatenation of some parts
pub(in crate::pdf) fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut hasher = Md5::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// SHA-256 of the concatenation of some parts
pub(super) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// RC4, which is its own inverse
pub(super) fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for (i, &k) in (0..=255u8).zip(key.iter().cycle()) {
        j = j.wrapping_add(state[usize::from(i)]).wrapping_add(k);
        state.swap(usize::from(i), usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(state[usize::from(i)]);
            state.swap(usize::from(i), usize::from(j));
            let index = state[usize::from(i)].wrapping_add(state[usize::from(j)]);
            byte ^ state[usize::from(index)]
        })
        .collect()
}

fn invalid_length(_: impl std::fmt::Display) -> FopError {
    FopError::Generic("AES: a key or a block has the wrong length".to_string())
}

fn encrypt_blocks<C>(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()>
where
    C: BlockModeEncrypt<BlockSize = aes::cipher::consts::U16> + KeyIvInit,
{
    let mut cipher = C::new_from_slices(key, iv).map_err(invalid_length)?;
    for chunk in data.chunks_mut(BLOCK) {
        let block = <&mut aes::Block>::try_from(chunk).map_err(invalid_length)?;
        cipher.encrypt_block(block);
    }
    Ok(())
}

fn decrypt_blocks<C>(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()>
where
    C: BlockModeDecrypt<BlockSize = aes::cipher::consts::U16> + KeyIvInit,
{
    let mut cipher = C::new_from_slices(key, iv).map_err(invalid_length)?;
    for chunk in data.chunks_mut(BLOCK) {
        let block = <&mut aes::Block>::try_from(chunk).map_err(invalid_length)?;
        cipher.decrypt_block(block);
    }
    Ok(())
}

/// AES in CBC mode without padding; the length of the key selects AES-128 or AES-256
pub(super) fn cbc_encrypt(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()> {
    if key.len() == 16 {
        encrypt_blocks::<cbc::Encryptor<Aes128>>(key, iv, data)
    } else {
        encrypt_blocks::<cbc::Encryptor<Aes256>>(key, iv, data)
    }
}

/// The inverse of [`cbc_encrypt`]
pub(super) fn cbc_decrypt(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()> {
    if key.len() == 16 {
        decrypt_blocks::<cbc::Decryptor<Aes128>>(key, iv, data)
    } else {
        decrypt_blocks::<cbc::Decryptor<Aes256>>(key, iv, data)
    }
}

/// Encrypt a string or a stream: a random initialisation vector, followed by the data
/// with the padding of RFC 8018 (7.6.2)
pub(super) fn encrypt_padded(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let iv = random::<BLOCK>()?;
    let padding = BLOCK - data.len() % BLOCK;
    let mut out = Vec::with_capacity(BLOCK + data.len() + padding);
    out.extend_from_slice(&iv);
    out.extend_from_slice(data);
    out.resize(BLOCK + data.len() + padding, padding as u8);
    cbc_encrypt(key, &iv, &mut out[BLOCK..])?;
    Ok(out)
}

/// The inverse of [`encrypt_padded`]
pub(super) fn decrypt_padded(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let malformed = || FopError::Generic("AES: the encrypted data is damaged".to_string());
    let (iv, body) = data.split_at_checked(BLOCK).ok_or_else(malformed)?;
    if body.is_empty() || body.len() % BLOCK != 0 {
        return Err(malformed());
    }
    let mut body = body.to_vec();
    cbc_decrypt(key, iv, &mut body)?;
    let padding = body.last().copied().map_or(0, usize::from);
    if !(1..=BLOCK).contains(&padding)
        || body[body.len() - padding..]
            .iter()
            .any(|&b| usize::from(b) != padding)
    {
        return Err(malformed());
    }
    body.truncate(body.len() - padding);
    Ok(body)
}

/// Algorithm 2.B of ISO 32000-2: the hash of a password for revision 6.
///
/// `user_value` is the 48-byte `/U` string for the owner password and empty for the
/// user password.
pub(super) fn hash_revision_6(password: &[u8], salt: &[u8], user_value: &[u8]) -> Result<[u8; 32]> {
    let mut key = sha256(&[password, salt, user_value]).to_vec();
    let mut round = 0usize;
    let mut last = 0u8;
    while round < 64 || usize::from(last) > round - 32 {
        let mut data = [password, key.as_slice(), user_value].concat().repeat(64);
        cbc_encrypt(&key[..16], &key[16..32], &mut data)?;
        // The first 16 bytes as a big-endian number modulo 3; 256 is 1 modulo 3.
        let remainder = data[..16].iter().map(|&b| u32::from(b)).sum::<u32>() % 3;
        last = data.last().copied().unwrap_or(0);
        key = match remainder {
            0 => Sha256::digest(&data).to_vec(),
            1 => Sha384::digest(&data).to_vec(),
            _ => Sha512::digest(&data).to_vec(),
        };
        round += 1;
    }
    let mut hash = [0; 32];
    hash.copy_from_slice(&key[..32]);
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rc4_test_vectors() {
        // From the original publication of the algorithm (sci.crypt, 1994)
        assert_eq!(hex(&rc4(b"Key", b"Plaintext")), "bbf316e8d940af0ad3");
        assert_eq!(hex(&rc4(b"Wiki", b"pedia")), "1021bf0420");
    }

    #[test]
    fn cbc_test_vectors() {
        // NIST SP 800-38A, F.2.1 and F.2.5, first block
        let iv: [u8; 16] = std::array::from_fn(|i| i as u8);
        let plain = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        let key_128 = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        let key_256 = [
            0x60, 0x3d, 0xeb, 0x10, 0x15, 0xca, 0x71, 0xbe, 0x2b, 0x73, 0xae, 0xf0, 0x85, 0x7d,
            0x77, 0x81, 0x1f, 0x35, 0x2c, 0x07, 0x3b, 0x61, 0x08, 0xd7, 0x2d, 0x98, 0x10, 0xa3,
            0x09, 0x14, 0xdf, 0xf4,
        ];
        for (key, expected) in [
            (&key_128[..], "7649abac8119b246cee98e9b12e9197d"),
            (&key_256[..], "f58c4c04d6e5f1ba779eabfb5f7bfbd6"),
        ] {
            let mut data = plain;
            cbc_encrypt(key, &iv, &mut data).expect("test: lengths are right");
            assert_eq!(hex(&data), expected);
            cbc_decrypt(key, &iv, &mut data).expect("test: lengths are right");
            assert_eq!(data, plain);
        }
    }

    #[test]
    fn padding_is_added_and_checked() {
        let key = [7; 32];
        for length in [0, 1, 15, 16, 17, 100] {
            let data = vec![b'x'; length];
            let encrypted = encrypt_padded(&key, &data).expect("test: encrypts");
            assert_eq!(encrypted.len(), 16 + (length / 16 + 1) * 16);
            assert_eq!(
                decrypt_padded(&key, &encrypted).expect("test: decrypts"),
                data
            );
        }
        assert!(decrypt_padded(&key, &[0; 16]).is_err());
        assert!(decrypt_padded(&key, &[0; 33]).is_err());
    }

    #[test]
    fn wrong_lengths_are_errors() {
        assert!(cbc_encrypt(&[0; 16], &[0; 16], &mut [0; 17]).is_err());
        assert!(cbc_encrypt(&[0; 20], &[0; 16], &mut [0; 16]).is_err());
    }

    /// Computed with an independent implementation written from ISO 32000-2,
    /// 7.6.4.3.4 (Python, `hashlib` and `cryptography`); the cases need 64, 77, 80
    /// and 66 rounds.
    #[test]
    fn hash_of_revision_6() {
        let user_value: Vec<u8> = (0..48).collect();
        let long = [b'p'; 127];
        for (password, salt, user_value, expected) in [
            (
                &b"user"[..],
                b"12345678",
                &[][..],
                "33a74805a1940282ca67d2b4938a4f77db6f69c75e92e9f281f0743ef0111571",
            ),
            (
                b"owner",
                b"abcdefgh",
                &user_value,
                "e4eb4cb643a70d7b4aa20dfdd1448ec14283e6184d750bb804bb60f7c6a7f762",
            ),
            (
                b"",
                &[0; 8],
                &[],
                "439feba099a63d0d035a1e5fb67ff307329189584956425aff2d3bd3d15edc60",
            ),
            (
                &long,
                b"saltsalt",
                &[],
                "d171a89cb4371e4180f3f6228831a897b33e2bdeb92a6d859e83cb354004dcd1",
            ),
        ] {
            let hash = hash_revision_6(password, salt, user_value).expect("test: hashes");
            assert_eq!(hex(&hash), expected);
        }
    }
}
