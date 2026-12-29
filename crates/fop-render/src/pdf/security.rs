//! Encryption with the standard security handler (ISO 32000-1, 7.6; ISO 32000-2, 7.6)
//!
//! - RC4 with a 128-bit key (`/V 2 /R 3`, PDF 1.4). Broken; only for old readers.
//! - AES-128 (`/V 4 /R 4`, PDF 1.6)
//! - AES-256 (`/V 5 /R 6`, PDF 2.0, and in PDF 1.7 with extension level 8)
//!
//! Keys, salts and initialisation vectors come from the entropy source of the
//! operating system.

mod primitives;

use fop_types::{FopError, Result};
use sha2::{Digest as _, Sha256};

use crate::pdf::document::object::{encode_pdf_doc, PdfDict, PdfValue};
pub(super) use primitives::md5;
use primitives::{
    cbc_decrypt, cbc_encrypt, decrypt_padded, encrypt_padded, hash_revision_6, random, rc4, sha256,
};

/// PDF encryption algorithm
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncryptionAlgorithm {
    /// RC4 with a 128-bit key (`/V 2 /R 3`).
    ///
    /// RC4 is broken and the password hash is fast to try. Use it only when a reader
    /// that knows nothing newer has to open the file.
    Rc4128,
    /// AES-128 (`/V 4 /R 4`)
    Aes128,
    /// AES-256 (`/V 5 /R 6`)
    #[default]
    Aes256,
}

impl EncryptionAlgorithm {
    /// The first PDF version that has the algorithm, as major and minor number
    pub fn required_version(self) -> (u32, u32) {
        match self {
            Self::Rc4128 => (1, 4),
            Self::Aes128 => (1, 6),
            // With the developer extension that `needs_extension` is about
            Self::Aes256 => (1, 7),
        }
    }

    /// Number of bytes of a password that count; readers ignore the rest
    #[must_use = "the result should be used"]
    pub fn password_length(self) -> usize {
        match self {
            Self::Rc4128 | Self::Aes128 => 32,
            Self::Aes256 => 127,
        }
    }

    /// Whether PDF 1.7 has the algorithm only as an extension
    pub(crate) fn needs_extension(self) -> bool {
        self == Self::Aes256
    }
}

/// PDF permission flags per PDF spec Table 3.20
///
/// These flags control what operations are allowed when the document
/// is opened with the user password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfPermissions {
    /// Allow printing (bit 3)
    pub allow_print: bool,
    /// Allow modifying content (bit 4)
    pub allow_modify: bool,
    /// Allow copying/extracting text (bit 5)
    pub allow_copy: bool,
    /// Allow adding/modifying annotations (bit 6)
    pub allow_annotations: bool,
    /// Allow filling form fields (bit 9) — always true for rev 3+
    pub allow_fill_forms: bool,
    /// Allow extracting for accessibility (bit 10)
    pub allow_accessibility: bool,
    /// Allow assembling document (bit 11)
    pub allow_assemble: bool,
    /// Allow high-quality printing (bit 12)
    pub allow_print_high_quality: bool,
}

impl Default for PdfPermissions {
    fn default() -> Self {
        Self {
            allow_print: true,
            allow_modify: true,
            allow_copy: true,
            allow_annotations: true,
            allow_fill_forms: true,
            allow_accessibility: true,
            allow_assemble: true,
            allow_print_high_quality: true,
        }
    }
}

impl PdfPermissions {
    /// Convert permissions to the 32-bit integer used in the /P entry
    ///
    /// Per PDF spec, bits 1-2 must be 0, bits 7-8 are reserved (1),
    /// bits 13-32 are reserved (1 for rev 3+).
    pub fn to_p_value(&self) -> i32 {
        let mut p: u32 = 0xFFFFF000; // Bits 13-32 all set

        // Bits 7-8 reserved, set to 1
        p |= 0b1100_0000;

        if self.allow_print {
            p |= 1 << 2; // bit 3
        }
        if self.allow_modify {
            p |= 1 << 3; // bit 4
        }
        if self.allow_copy {
            p |= 1 << 4; // bit 5
        }
        if self.allow_annotations {
            p |= 1 << 5; // bit 6
        }
        if self.allow_fill_forms {
            p |= 1 << 8; // bit 9
        }
        if self.allow_accessibility {
            p |= 1 << 9; // bit 10
        }
        if self.allow_assemble {
            p |= 1 << 10; // bit 11
        }
        if self.allow_print_high_quality {
            p |= 1 << 11; // bit 12
        }

        p as i32
    }
}

/// PDF encryption settings
#[derive(Debug, Clone)]
pub struct PdfSecurity {
    /// Password that gives all rights.
    ///
    /// When it is empty the user password takes its place, or a random one when
    /// permissions are withheld, because the user password would lift them.
    pub owner_password: String,
    /// Password required to open the document; empty when anybody may open it
    pub user_password: String,
    /// What a reader who has only the user password may do
    pub permissions: PdfPermissions,
    /// Encryption algorithm
    pub algorithm: EncryptionAlgorithm,
}

impl PdfSecurity {
    /// Settings for RC4-128, which is broken: prefer [`Self::new_aes256`]
    pub fn new(owner_password: &str, user_password: &str, permissions: PdfPermissions) -> Self {
        Self::with_algorithm(
            owner_password,
            user_password,
            permissions,
            EncryptionAlgorithm::Rc4128,
        )
    }

    /// Settings for AES-128
    pub fn new_aes128(
        owner_password: &str,
        user_password: &str,
        permissions: PdfPermissions,
    ) -> Self {
        Self::with_algorithm(
            owner_password,
            user_password,
            permissions,
            EncryptionAlgorithm::Aes128,
        )
    }

    /// Settings for AES-256
    pub fn new_aes256(
        owner_password: &str,
        user_password: &str,
        permissions: PdfPermissions,
    ) -> Self {
        Self::with_algorithm(
            owner_password,
            user_password,
            permissions,
            EncryptionAlgorithm::Aes256,
        )
    }

    /// Settings for an algorithm
    pub fn with_algorithm(
        owner_password: &str,
        user_password: &str,
        permissions: PdfPermissions,
        algorithm: EncryptionAlgorithm,
    ) -> Self {
        Self {
            owner_password: owner_password.to_string(),
            user_password: user_password.to_string(),
            permissions,
            algorithm,
        }
    }

    /// Check that the algorithm can represent the passwords.
    ///
    /// # Errors
    ///
    /// When a password has characters that the algorithm cannot represent.
    pub fn check_passwords(&self) -> Result<()> {
        password_bytes(&self.user_password, self.algorithm)?;
        password_bytes(&self.owner_password, self.algorithm)?;
        Ok(())
    }

    /// Which passwords, `user` or `owner`, are longer than the algorithm allows. Only their
    /// first [`EncryptionAlgorithm::password_length`] bytes count.
    #[must_use = "the result should be used"]
    pub fn shortened_passwords(&self) -> Vec<&'static str> {
        let is_long = |password: &str| {
            password_bytes(password, self.algorithm)
                .is_ok_and(|bytes| bytes.len() > self.algorithm.password_length())
        };
        let passwords = [
            ("user", &self.user_password),
            ("owner", &self.owner_password),
        ];
        let long = passwords.iter().filter(|(_, password)| is_long(password));
        long.map(|(kind, _)| *kind).collect()
    }

    /// Whether the restrictions hold for nobody, because both passwords are the same as far
    /// as they count
    #[must_use = "the result should be used"]
    pub fn has_useless_restrictions(&self) -> bool {
        let encoded = |password: &str| encode_password(password, self.algorithm).ok();
        self.permissions != PdfPermissions::default()
            && !self.owner_password.is_empty()
            && encoded(&self.owner_password) == encoded(&self.user_password)
    }

    /// Compute the encryption dictionary and the key of a file.
    ///
    /// `file_id` is the first string of `/ID`; AES-256 does not depend on it.
    ///
    /// # Errors
    ///
    /// When a password has characters that the algorithm cannot represent, or when the
    /// operating system has no random numbers.
    pub fn compute_encryption_dict(&self, file_id: &[u8]) -> Result<EncryptionDict> {
        let user = encode_password(&self.user_password, self.algorithm)?;
        let owner = if !self.owner_password.is_empty() {
            encode_password(&self.owner_password, self.algorithm)?
        } else if self.permissions == PdfPermissions::default() {
            user.clone()
        } else {
            hex(&random::<16>()?).into_bytes()
        };
        let p_value = self.permissions.to_p_value();
        match self.algorithm {
            EncryptionAlgorithm::Rc4128 | EncryptionAlgorithm::Aes128 => {
                Ok(legacy_dict(self.algorithm, &owner, &user, p_value, file_id))
            }
            EncryptionAlgorithm::Aes256 => revision_6_dict(&owner, &user, p_value),
        }
    }
}

/// The bytes of a password that count (Algorithm 2, step a, and Algorithm 2.A, step a)
fn encode_password(password: &str, algorithm: EncryptionAlgorithm) -> Result<Vec<u8>> {
    let mut bytes = password_bytes(password, algorithm)?;
    bytes.truncate(algorithm.password_length());
    Ok(bytes)
}

/// All bytes of a password in the encoding of an algorithm
fn password_bytes(password: &str, algorithm: EncryptionAlgorithm) -> Result<Vec<u8>> {
    if algorithm == EncryptionAlgorithm::Aes256 {
        let prepared = stringprep::saslprep(password).map_err(|_| {
            FopError::Generic(
                "the password has characters that AES-256 encryption does not allow \
                 (ISO 32000-2, 7.6.4.3.3: SASLprep)"
                    .to_string(),
            )
        })?;
        return Ok(prepared.as_bytes().to_vec());
    }
    encode_pdf_doc(password).ok_or_else(|| {
        FopError::Generic(
            "the password has characters outside PDFDocEncoding, which RC4 and AES-128 \
             encryption need; AES-256 allows them"
                .to_string(),
        )
    })
}

/// Padding of short passwords (Algorithm 2, step a)
const PADDING: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// Pad or cut a password to 32 bytes
fn pad_password(password: &[u8]) -> [u8; 32] {
    let mut padded = [0; 32];
    for (target, &byte) in padded.iter_mut().zip(password.iter().chain(&PADDING)) {
        *target = byte;
    }
    padded
}

/// RC4 with the key and then with 19 keys derived from it.
///
/// This is its own inverse: each pass is an exclusive or with a key stream.
fn rc4_twenty_times(key: &[u8], data: &[u8]) -> Vec<u8> {
    (0..20u8).fold(data.to_vec(), |data, i| {
        let key: Vec<u8> = key.iter().map(|byte| byte ^ i).collect();
        rc4(&key, &data)
    })
}

/// The RC4 key that an owner password gives (Algorithm 3, steps a to d)
fn owner_key(owner: &[u8]) -> [u8; 16] {
    (0..50).fold(md5(&[&pad_password(owner)]), |hash, _| md5(&[&hash]))
}

/// The key of a file for revisions 3 and 4 (Algorithm 2), with a padded user password
fn legacy_file_key(user: &[u8; 32], o_value: &[u8], p_value: i32, file_id: &[u8]) -> [u8; 16] {
    let hash = md5(&[user, o_value, &p_value.to_le_bytes(), file_id]);
    (0..50).fold(hash, |hash, _| md5(&[&hash]))
}

/// The part of `/U` that is checked for revisions 3 and 4 (Algorithm 5)
fn legacy_user_check(key: &[u8], file_id: &[u8]) -> Vec<u8> {
    rc4_twenty_times(key, &md5(&[&PADDING, file_id]))
}

fn legacy_dict(
    algorithm: EncryptionAlgorithm,
    owner: &[u8],
    user: &[u8],
    p_value: i32,
    file_id: &[u8],
) -> EncryptionDict {
    let user = pad_password(user);
    let o_value = rc4_twenty_times(&owner_key(owner), &user);
    let key = legacy_file_key(&user, &o_value, p_value, file_id);
    let mut u_value = legacy_user_check(&key, file_id);
    // The rest is arbitrary.
    u_value.resize(32, 0);
    let (version, revision) = match algorithm {
        EncryptionAlgorithm::Rc4128 => (2, 3),
        _ => (4, 4),
    };
    EncryptionDict {
        o_value,
        u_value,
        oe_value: None,
        ue_value: None,
        perms_value: None,
        p_value,
        encryption_key: key.to_vec(),
        key_length: 128,
        revision,
        version,
        algorithm,
    }
}

/// Algorithms 8, 9 and 10 of ISO 32000-2
fn revision_6_dict(owner: &[u8], user: &[u8], p_value: i32) -> Result<EncryptionDict> {
    let file_key = random::<32>()?;
    // The hash, the validation salt and the key salt; and the encrypted file key
    let value = |password: &[u8], user_value: &[u8]| -> Result<(Vec<u8>, Vec<u8>)> {
        let validation_salt = random::<8>()?;
        let key_salt = random::<8>()?;
        let mut value = hash_revision_6(password, &validation_salt, user_value)?.to_vec();
        value.extend_from_slice(&validation_salt);
        value.extend_from_slice(&key_salt);
        let mut encrypted_key = file_key.to_vec();
        let key = hash_revision_6(password, &key_salt, user_value)?;
        cbc_encrypt(&key, &[0; 16], &mut encrypted_key)?;
        Ok((value, encrypted_key))
    };
    let (u_value, ue_value) = value(user, &[])?;
    let (o_value, oe_value) = value(owner, &u_value)?;

    let mut perms = [0xFF; 16];
    perms[..4].copy_from_slice(&p_value.to_le_bytes());
    // Metadata is encrypted, too.
    perms[8..12].copy_from_slice(b"Tadb");
    perms[12..].copy_from_slice(&random::<4>()?);
    // One block with an initialisation vector of zeros is ECB mode.
    cbc_encrypt(&file_key, &[0; 16], &mut perms)?;

    Ok(EncryptionDict {
        o_value,
        u_value,
        oe_value: Some(oe_value),
        ue_value: Some(ue_value),
        perms_value: Some(perms.to_vec()),
        p_value,
        encryption_key: file_key.to_vec(),
        key_length: 256,
        revision: 6,
        version: 5,
        algorithm: EncryptionAlgorithm::Aes256,
    })
}

/// Entries of the encryption dictionary, and the key of the file
#[derive(Clone)]
pub struct EncryptionDict {
    /// `/O`: 32 bytes, for AES-256 48 bytes
    pub o_value: Vec<u8>,
    /// `/U`: 32 bytes, for AES-256 48 bytes
    pub u_value: Vec<u8>,
    /// `/OE`: the file key encrypted for the owner (32 bytes, AES-256 only)
    pub oe_value: Option<Vec<u8>>,
    /// `/UE`: the file key encrypted for the user (32 bytes, AES-256 only)
    pub ue_value: Option<Vec<u8>>,
    /// `/Perms`: the encrypted permissions (16 bytes, AES-256 only)
    pub perms_value: Option<Vec<u8>>,
    /// `/P`: the permission flags
    pub p_value: i32,
    /// The key of the file
    pub encryption_key: Vec<u8>,
    /// Length of the key in bits
    pub key_length: u32,
    /// `/R`
    pub revision: u32,
    /// `/V`
    pub version: u32,
    /// Encryption algorithm
    pub algorithm: EncryptionAlgorithm,
}

impl std::fmt::Debug for EncryptionDict {
    /// Everything but the key of the file
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptionDict")
            .field("algorithm", &self.algorithm)
            .field("revision", &self.revision)
            .field("p_value", &self.p_value)
            .finish_non_exhaustive()
    }
}

impl EncryptionDict {
    /// Encrypt a string or the data of a stream of an object (Algorithm 1 and 1.A)
    ///
    /// # Errors
    ///
    /// When the operating system has no random numbers for the initialisation vector.
    pub fn encrypt_data(&self, data: &[u8], obj_num: u32, gen_num: u16) -> Result<Vec<u8>> {
        match self.algorithm {
            EncryptionAlgorithm::Rc4128 => Ok(rc4(&self.object_key(obj_num, gen_num), data)),
            EncryptionAlgorithm::Aes128 => encrypt_padded(&self.object_key(obj_num, gen_num), data),
            EncryptionAlgorithm::Aes256 => encrypt_padded(&self.encryption_key, data),
        }
    }

    /// The inverse of [`Self::encrypt_data`]
    ///
    /// # Errors
    ///
    /// When the data is not what an encryption with this key gives.
    pub fn decrypt_data(&self, data: &[u8], obj_num: u32, gen_num: u16) -> Result<Vec<u8>> {
        match self.algorithm {
            EncryptionAlgorithm::Rc4128 => Ok(rc4(&self.object_key(obj_num, gen_num), data)),
            EncryptionAlgorithm::Aes128 => decrypt_padded(&self.object_key(obj_num, gen_num), data),
            EncryptionAlgorithm::Aes256 => decrypt_padded(&self.encryption_key, data),
        }
    }

    /// The key of an object for RC4 and AES-128 (Algorithm 1)
    fn object_key(&self, obj_num: u32, gen_num: u16) -> [u8; 16] {
        let salt: &[u8] = match self.algorithm {
            EncryptionAlgorithm::Rc4128 => b"",
            _ => b"sAlT",
        };
        md5(&[
            &self.encryption_key,
            &obj_num.to_le_bytes()[..3],
            &gen_num.to_le_bytes(),
            salt,
        ])
    }

    /// The `/Encrypt` dictionary
    pub(crate) fn to_dict(&self) -> PdfDict {
        let mut dict = PdfDict::new()
            .with("Filter", PdfValue::name("Standard"))
            .with("V", i64::from(self.version))
            .with("R", i64::from(self.revision))
            .with("Length", i64::from(self.key_length))
            .with("P", i64::from(self.p_value))
            .with("O", PdfValue::Bytes(self.o_value.clone()))
            .with("U", PdfValue::Bytes(self.u_value.clone()));
        for (key, value) in [
            ("OE", &self.oe_value),
            ("UE", &self.ue_value),
            ("Perms", &self.perms_value),
        ] {
            if let Some(value) = value {
                dict.insert(key, PdfValue::Bytes(value.clone()));
            }
        }
        let (method, length) = match self.algorithm {
            EncryptionAlgorithm::Rc4128 => return dict,
            EncryptionAlgorithm::Aes128 => ("AESV2", 16i64),
            EncryptionAlgorithm::Aes256 => ("AESV3", 32),
        };
        let filter = PdfDict::new()
            .with("AuthEvent", PdfValue::name("DocOpen"))
            .with("CFM", PdfValue::name(method))
            .with("Length", length);
        dict.with("CF", PdfDict::new().with("StdCF", filter))
            .with("StmF", PdfValue::name("StdCF"))
            .with("StrF", PdfValue::name("StdCF"))
    }

    /// Whether a dictionary asks for one of the methods of [`EncryptionAlgorithm`].
    ///
    /// ISO 32000 allows others: shorter keys, crypt filters that differ for strings and
    /// streams, and other security handlers.
    pub(crate) fn is_known(dict: &PdfDict) -> bool {
        let integer = |key: &str| dict.get(key).and_then(PdfValue::as_integer);
        let filter = |key: &str| dict.get(key).and_then(PdfValue::as_name);
        let method = || {
            let filters = dict.get("CF")?.as_dict()?;
            filters
                .get(filter("StmF")?)?
                .as_dict()?
                .get("CFM")?
                .as_name()
        };
        dict.get("Filter").and_then(PdfValue::as_name) == Some("Standard")
            && match (integer("V"), integer("R")) {
                (Some(2), Some(3)) => integer("Length") == Some(128),
                (Some(4), Some(4)) => method() == Some("AESV2") && filter("StmF") == filter("StrF"),
                (Some(5), Some(6)) => true,
                _ => false,
            }
    }

    /// Read an `/Encrypt` dictionary and check that its entries belong together.
    ///
    /// The key of the file is missing in the result; see [`Self::unlock`].
    ///
    /// # Errors
    ///
    /// Everything that is wrong with the dictionary.
    pub(crate) fn from_dict(dict: &PdfDict) -> std::result::Result<Self, String> {
        let integer = |key: &str| {
            dict.get(key)
                .and_then(PdfValue::as_integer)
                .ok_or_else(|| format!("/{key} is missing or not an integer"))
        };
        let string = |key: &str, length: usize| {
            let bytes = dict
                .get(key)
                .and_then(PdfValue::as_bytes)
                .ok_or_else(|| format!("/{key} is missing or not a string"))?;
            if bytes.len() == length {
                Ok(bytes.to_vec())
            } else {
                Err(format!(
                    "/{key} has {} bytes instead of {length}",
                    bytes.len()
                ))
            }
        };
        if dict.get("Filter").and_then(PdfValue::as_name) != Some("Standard") {
            return Err("/Filter is not /Standard".to_string());
        }
        let (version, revision) = (integer("V")?, integer("R")?);
        let method = || {
            let filter = dict.get("StmF").and_then(PdfValue::as_name)?;
            if dict.get("StrF").and_then(PdfValue::as_name) != Some(filter) {
                return None;
            }
            dict.get("CF")?
                .as_dict()?
                .get(filter)?
                .as_dict()?
                .get("CFM")?
                .as_name()
        };
        let (algorithm, expected_length) = match (version, revision) {
            (2, 3) => (EncryptionAlgorithm::Rc4128, 128),
            (4, 4) if method() == Some("AESV2") => (EncryptionAlgorithm::Aes128, 128),
            (5, 6) if method() == Some("AESV3") => (EncryptionAlgorithm::Aes256, 256),
            (4, 4) | (5, 6) => {
                return Err("/StmF and /StrF do not name one AES crypt filter".to_string())
            }
            _ => return Err(format!("/V {version} /R {revision} is not supported")),
        };
        let key_length = match dict.get("Length") {
            None if version == 2 => 40,
            None => expected_length,
            Some(_) => integer("Length")?,
        };
        if key_length != expected_length {
            return Err(format!(
                "/Length is {key_length} instead of {expected_length}"
            ));
        }
        let permissions = integer("P")?;
        // Signed in PDF 1.7, unsigned in PDF 2.0
        let p_value = i32::try_from(permissions)
            .or_else(|_| u32::try_from(permissions).map(|flags| flags as i32))
            .map_err(|_| format!("/P {permissions} is not a 32-bit number"))?;
        let is_aes_256 = algorithm == EncryptionAlgorithm::Aes256;
        let hash_length = if is_aes_256 { 48 } else { 32 };
        let optional = |key, length| is_aes_256.then(|| string(key, length)).transpose();
        Ok(Self {
            o_value: string("O", hash_length)?,
            u_value: string("U", hash_length)?,
            oe_value: optional("OE", 32)?,
            ue_value: optional("UE", 32)?,
            perms_value: optional("Perms", 16)?,
            p_value,
            encryption_key: Vec::new(),
            key_length: expected_length as u32,
            revision: revision as u32,
            version: version as u32,
            algorithm,
        })
    }

    /// Find the key of the file with the user or the owner password.
    ///
    /// Returns whether the password is right (Algorithms 6, 7, 11, 12 and 13).
    pub(crate) fn unlock(&mut self, password: &str, file_id: &[u8]) -> Result<bool> {
        let Ok(password) = encode_password(password, self.algorithm) else {
            return Ok(false);
        };
        if self.algorithm == EncryptionAlgorithm::Aes256 {
            return self.unlock_revision_6(&password);
        }
        let from_owner = rc4_twenty_times(&owner_key(&password), &self.o_value);
        for user in [pad_password(&password), pad_password(&from_owner)] {
            let key = legacy_file_key(&user, &self.o_value, self.p_value, file_id);
            if self.u_value.starts_with(&legacy_user_check(&key, file_id)) {
                self.encryption_key = key.to_vec();
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn unlock_revision_6(&mut self, password: &[u8]) -> Result<bool> {
        for (value, encrypted_key, user_value) in [
            (&self.u_value, &self.ue_value, &[][..]),
            (&self.o_value, &self.oe_value, self.u_value.as_slice()),
        ] {
            let (Some(hash), Some(validation_salt), Some(key_salt), Some(encrypted_key)) = (
                value.get(..32),
                value.get(32..40),
                value.get(40..48),
                encrypted_key,
            ) else {
                return Ok(false);
            };
            if hash_revision_6(password, validation_salt, user_value)? != hash {
                continue;
            }
            let key = hash_revision_6(password, key_salt, user_value)?;
            let mut file_key = encrypted_key.clone();
            cbc_decrypt(&key, &[0; 16], &mut file_key)?;
            let mut perms = self.perms_value.clone().unwrap_or_default();
            cbc_decrypt(&file_key, &[0; 16], &mut perms)?;
            if perms.get(..4) != Some(&self.p_value.to_le_bytes())
                || perms.get(9..12) != Some(b"adb")
            {
                return Err(FopError::Generic(
                    "/Perms does not agree with /P: the permissions were changed".to_string(),
                ));
            }
            self.encryption_key = file_key;
            return Ok(true);
        }
        Ok(false)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A 16-byte file identifier that depends only on a seed
#[cfg(test)]
pub(crate) fn generate_file_id(seed: &str) -> Vec<u8> {
    md5(&[seed.as_bytes()]).to_vec()
}

/// A file identifier from the content of a file
pub(crate) fn digest_file_id(parts: &[&[u8]]) -> Vec<u8> {
    sha256(parts)[..16].to_vec()
}

/// The same as [`digest_file_id`] for content that is not kept
#[derive(Debug, Default)]
pub(crate) struct ContentDigest(Sha256);

impl ContentDigest {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// The identifier for what there is so far
    pub fn file_id(&self) -> Vec<u8> {
        self.0.clone().finalize()[..16].to_vec()
    }
}

/// A random file identifier
pub(crate) fn random_file_id() -> Result<Vec<u8>> {
    random::<16>().map(|id| id.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALGORITHMS: [EncryptionAlgorithm; 3] = [
        EncryptionAlgorithm::Rc4128,
        EncryptionAlgorithm::Aes128,
        EncryptionAlgorithm::Aes256,
    ];

    fn restricted() -> PdfPermissions {
        PdfPermissions {
            allow_print: false,
            ..Default::default()
        }
    }

    fn unlock(dict: &EncryptionDict, password: &str, id: &[u8]) -> Option<Vec<u8>> {
        let mut dict = EncryptionDict::from_dict(&dict.to_dict()).expect("test: consistent");
        assert!(dict.encryption_key.is_empty());
        dict.unlock(password, id)
            .expect("test: no damage")
            .then_some(dict.encryption_key)
    }

    #[test]
    fn test_permissions_default_all_allowed() {
        let perms = PdfPermissions::default();
        let p = perms.to_p_value();
        // All permission bits should be set
        assert!(p & (1 << 2) != 0); // print
        assert!(p & (1 << 3) != 0); // modify
        assert!(p & (1 << 4) != 0); // copy
        assert!(p & (1 << 5) != 0); // annotations
    }

    #[test]
    fn test_permissions_restricted() {
        let perms = PdfPermissions {
            allow_print: false,
            allow_copy: false,
            allow_modify: false,
            allow_annotations: false,
            ..Default::default()
        };
        let p = perms.to_p_value();
        assert!(p & (1 << 2) == 0); // no print
        assert!(p & (1 << 3) == 0); // no modify
        assert!(p & (1 << 4) == 0); // no copy
        assert!(p & (1 << 5) == 0); // no annotations
    }

    #[test]
    fn test_permissions_all_denied() {
        let perms = PdfPermissions {
            allow_print: false,
            allow_modify: false,
            allow_copy: false,
            allow_annotations: false,
            allow_fill_forms: false,
            allow_accessibility: false,
            allow_assemble: false,
            allow_print_high_quality: false,
        };
        let p = perms.to_p_value();
        // None of the user-controlled permission bits should be set
        assert_eq!(p & (1 << 2), 0); // no print
        assert_eq!(p & (1 << 3), 0); // no modify
        assert_eq!(p & (1 << 4), 0); // no copy
        assert_eq!(p & (1 << 5), 0); // no annotations
        assert_eq!(p & (1 << 8), 0); // no fill forms
        assert_eq!(p & (1 << 9), 0); // no accessibility
        assert_eq!(p & (1 << 10), 0); // no assemble
        assert_eq!(p & (1 << 11), 0); // no high-quality print
    }

    #[test]
    fn test_permissions_only_print_allowed() {
        let perms = PdfPermissions {
            allow_print: true,
            allow_modify: false,
            allow_copy: false,
            allow_annotations: false,
            allow_fill_forms: false,
            allow_accessibility: false,
            allow_assemble: false,
            allow_print_high_quality: false,
        };
        let p = perms.to_p_value();
        assert_ne!(p & (1 << 2), 0); // print allowed
        assert_eq!(p & (1 << 3), 0); // no modify
        assert_eq!(p & (1 << 4), 0); // no copy
    }

    #[test]
    fn passwords_are_padded_or_cut() {
        assert_eq!(pad_password(b""), PADDING);
        let short = pad_password(b"test");
        assert_eq!(&short[..4], b"test");
        assert_eq!(&short[4..], &PADDING[..28]);
        assert_eq!(pad_password(&[b'a'; 40]), [b'a'; 32]);
    }

    #[test]
    fn only_the_right_passwords_open() {
        let id = generate_file_id("doc");
        for algorithm in ALGORITHMS {
            let security = PdfSecurity::with_algorithm("owner", "user", restricted(), algorithm);
            let dict = security.compute_encryption_dict(&id).expect("test: valid");
            for right in ["owner", "user"] {
                assert_eq!(unlock(&dict, right, &id), Some(dict.encryption_key.clone()));
            }
            for wrong in ["", "User", "owner ", "\u{65E5}"] {
                assert_eq!(unlock(&dict, wrong, &id), None, "{algorithm:?} {wrong:?}");
            }
        }
    }

    /// ISO 32000-1, 7.6.3.4, Algorithm 3, step a: without an owner password the user
    /// password takes its place. An empty owner password must not open the document.
    #[test]
    fn a_user_password_alone_is_required() {
        let id = generate_file_id("doc");
        for algorithm in ALGORITHMS {
            for permissions in [PdfPermissions::default(), restricted()] {
                let security = PdfSecurity::with_algorithm("", "secret", permissions, algorithm);
                let dict = security.compute_encryption_dict(&id).expect("test: valid");
                assert_eq!(unlock(&dict, "", &id), None, "{algorithm:?}");
                assert!(unlock(&dict, "secret", &id).is_some());
            }
        }
    }

    #[test]
    fn without_an_owner_password_the_user_password_does_not_lift_restrictions() {
        for algorithm in [EncryptionAlgorithm::Rc4128, EncryptionAlgorithm::Aes128] {
            let security = PdfSecurity::with_algorithm("", "secret", restricted(), algorithm);
            let dict = security
                .compute_encryption_dict(b"id")
                .expect("test: valid");
            let as_owner = rc4_twenty_times(&owner_key(b"secret"), &dict.o_value);
            assert_ne!(as_owner, pad_password(b"secret"));
        }
        let security = PdfSecurity::new_aes256("", "secret", restricted());
        let dict = security.compute_encryption_dict(&[]).expect("test: valid");
        let as_owner = hash_revision_6(b"secret", &dict.o_value[32..40], &dict.u_value);
        assert_ne!(as_owner.expect("test: hashes")[..], dict.o_value[..32]);
    }

    #[test]
    fn data_survives_encryption_and_differs_between_objects() {
        for algorithm in ALGORITHMS {
            let security = PdfSecurity::with_algorithm("o", "u", restricted(), algorithm);
            let dict = security
                .compute_encryption_dict(b"id")
                .expect("test: valid");
            for data in [&b""[..], b"16 bytes exactly", b"some text that is longer"] {
                let first = dict.encrypt_data(data, 5, 0).expect("test: encrypts");
                let second = dict.encrypt_data(data, 6, 0).expect("test: encrypts");
                assert_eq!(dict.decrypt_data(&first, 5, 0).expect("test"), data);
                if !data.is_empty() {
                    assert_ne!(first, second);
                    assert!(!first.windows(data.len()).any(|part| part == data));
                }
            }
        }
    }

    #[test]
    fn two_documents_with_one_password_share_nothing() {
        let security = PdfSecurity::new_aes256("owner", "user", restricted());
        let a = security.compute_encryption_dict(b"").expect("test: valid");
        let b = security.compute_encryption_dict(b"").expect("test: valid");
        assert_ne!(a.u_value, b.u_value);
        assert_ne!(a.o_value, b.o_value);
        assert_ne!(a.ue_value, b.ue_value);
        assert_ne!(a.encryption_key, b.encryption_key);
        assert_ne!(
            a.encrypt_data(b"same", 1, 0).expect("test"),
            a.encrypt_data(b"same", 1, 0).expect("test"),
            "initialisation vectors are random"
        );
    }

    /// ISO 32000-2, table 21: `/O` and `/U` have 48 bytes, `/OE` and `/UE` 32 bytes and
    /// `/Perms` 16 bytes.
    #[test]
    fn lengths_of_the_entries() {
        let dict = PdfSecurity::new_aes256("owner", "user", restricted())
            .compute_encryption_dict(&[])
            .expect("test: valid");
        let length = |value: &Option<Vec<u8>>| value.as_ref().map(Vec::len);
        assert_eq!((dict.o_value.len(), dict.u_value.len()), (48, 48));
        assert_eq!(length(&dict.oe_value), Some(32));
        assert_eq!(length(&dict.ue_value), Some(32));
        assert_eq!(length(&dict.perms_value), Some(16));
        assert_eq!((dict.version, dict.revision, dict.key_length), (5, 6, 256));

        for (algorithm, numbers) in [
            (EncryptionAlgorithm::Rc4128, (2, 3, 128)),
            (EncryptionAlgorithm::Aes128, (4, 4, 128)),
        ] {
            let dict = PdfSecurity::with_algorithm("o", "u", restricted(), algorithm)
                .compute_encryption_dict(b"id")
                .expect("test: valid");
            assert_eq!((dict.o_value.len(), dict.u_value.len()), (32, 32));
            assert_eq!((dict.version, dict.revision, dict.key_length), numbers);
        }
    }

    #[test]
    fn damaged_dictionaries_are_refused() {
        let dict = PdfSecurity::new_aes256("owner", "user", restricted())
            .compute_encryption_dict(&[])
            .expect("test: valid")
            .to_dict();
        for (key, value, message) in [
            ("UE", PdfValue::Bytes(vec![0; 48]), "/UE has 48 bytes"),
            ("O", PdfValue::Null, "/O is missing"),
            ("StrF", PdfValue::name("Identity"), "crypt filter"),
            ("R", PdfValue::Integer(5), "not supported"),
            ("Length", PdfValue::Integer(128), "/Length is 128"),
            ("P", PdfValue::Integer(4_294_967_296), "32-bit"),
        ] {
            let error = EncryptionDict::from_dict(&dict.clone().with(key, value))
                .expect_err("test: damaged");
            assert!(error.contains(message), "{error}");
        }
        let changed = dict.with("P", PdfValue::Integer(-4));
        let mut changed = EncryptionDict::from_dict(&changed).expect("test: consistent");
        let error = changed.unlock("user", &[]).expect_err("test: changed");
        assert!(error.to_string().contains("/Perms"));
    }

    #[test]
    fn passwords_outside_the_encoding() {
        for algorithm in [EncryptionAlgorithm::Rc4128, EncryptionAlgorithm::Aes128] {
            let security = PdfSecurity::with_algorithm("", "\u{65E5}", restricted(), algorithm);
            let error = security
                .compute_encryption_dict(b"id")
                .expect_err("test: not in PDFDocEncoding");
            assert!(error.to_string().contains("AES-256"));
        }
        assert_eq!(
            encode_password("\u{E9}\u{20AC}", EncryptionAlgorithm::Rc4128).expect("test"),
            [0xE9, 0xA0]
        );
        // SASLprep composes characters and turns a no-break space into a space.
        assert_eq!(
            encode_password("e\u{301}\u{A0}x", EncryptionAlgorithm::Aes256).expect("test"),
            "\u{E9} x".as_bytes()
        );
        assert!(encode_password("a\u{7}", EncryptionAlgorithm::Aes256).is_err());
        let long = encode_password(&"\u{65E5}".repeat(100), EncryptionAlgorithm::Aes256);
        assert_eq!(long.expect("test: valid").len(), 127);
    }

    /// ISO 32000-1, Algorithm 2, step a: exactly 32 bytes; ISO 32000-2, Algorithm 2.A,
    /// step a: at most 127
    #[test]
    fn the_end_of_long_passwords_does_not_count() {
        for (algorithm, length) in ALGORITHMS.into_iter().zip([32, 32, 127]) {
            let common = "x".repeat(length);
            let [a, b] =
                ["a", "b"].map(|end| encode_password(&format!("{common}{end}"), algorithm));
            assert_eq!(a.expect("test: valid"), common.as_bytes(), "{algorithm:?}");
            assert_eq!(b.expect("test: valid"), common.as_bytes(), "{algorithm:?}");
        }
    }

    #[test]
    fn the_key_is_not_in_debug_output() {
        let dict = PdfSecurity::new_aes256("owner", "user", restricted())
            .compute_encryption_dict(&[])
            .expect("test: valid");
        let text = format!("{dict:?}");
        assert!(
            !text.contains("encryption_key") && !text.contains("ue_value"),
            "{text}"
        );
    }

    #[test]
    fn the_strongest_algorithm_is_the_default() {
        assert_eq!(EncryptionAlgorithm::default(), EncryptionAlgorithm::Aes256);
    }

    #[test]
    fn file_ids_depend_on_the_seed() {
        assert_eq!(generate_file_id("doc1").len(), 16);
        assert_ne!(generate_file_id("doc1"), generate_file_id("doc2"));
        assert_ne!(
            random_file_id().expect("test"),
            random_file_id().expect("test")
        );
    }
}
