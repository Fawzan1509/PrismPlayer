use aes::{Aes128, Aes192, Aes256};
use aes_gcm::aead::{Aead, KeyInit as GcmKeyInit, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, AesGcm};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use ctr::cipher::StreamCipher;
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use serde::Deserialize;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

#[derive(Debug, Deserialize)]
pub struct SubtleRequest {
    pub op: String,
    #[serde(default)]
    pub alg: String,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub iv: String,
    #[serde(default)]
    pub aad: String,
    #[serde(default)]
    pub salt: String,
    #[serde(rename = "tagLength")]
    pub tag_length: Option<u32>,
    pub iterations: Option<u32>,
    pub length: Option<u32>,
}

fn b64_dec(raw: &str, label: &str) -> Result<Vec<u8>, String> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    B64.decode(raw.trim())
        .map_err(|e| format!("crypto.subtle: invalid base64 for {label}: {e}"))
}

fn hmac_sign_with_hash(hash: &str, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    match hash.to_ascii_uppercase().as_str() {
        "SHA-1" | "SHA1" => {
            let mut mac =
                <Hmac<Sha1> as Mac>::new_from_slice(key).map_err(|e| format!("HMAC-SHA1: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        "SHA-256" | "SHA256" | "" => {
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA256: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        "SHA-384" | "SHA384" => {
            let mut mac = <Hmac<Sha384> as Mac>::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA384: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        "SHA-512" | "SHA512" => {
            let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA512: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        other => Err(format!("crypto.subtle: unsupported HMAC hash '{other}'")),
    }
}

fn aes_gcm_crypt(
    encrypt: bool,
    key: &[u8],
    iv: &[u8],
    aad: &[u8],
    data: &[u8],
    tag_bits: u32,
) -> Result<Vec<u8>, String> {
    if tag_bits != 128 {
        return Err(format!(
            "crypto.subtle: AES-GCM tagLength {tag_bits} not supported (use 128)"
        ));
    }
    let payload = Payload { msg: data, aad };
    match (key.len(), iv.len()) {
        (16, 12) => {
            let cipher = Aes128Gcm::new_from_slice(key).map_err(|e| format!("AES-GCM-128: {e}"))?;
            if encrypt {
                cipher.encrypt(iv.into(), payload)
            } else {
                cipher.decrypt(iv.into(), payload)
            }
            .map_err(|_| "AES-GCM authentication failed".to_string())
        }
        (32, 12) => {
            let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("AES-GCM-256: {e}"))?;
            if encrypt {
                cipher.encrypt(iv.into(), payload)
            } else {
                cipher.decrypt(iv.into(), payload)
            }
            .map_err(|_| "AES-GCM authentication failed".to_string())
        }
        (16, 16) => {
            type Aes128Gcm16 = AesGcm<Aes128, aes_gcm::aead::generic_array::typenum::U16>;
            let cipher =
                Aes128Gcm16::new_from_slice(key).map_err(|e| format!("AES-GCM-128: {e}"))?;
            if encrypt {
                cipher.encrypt(iv.into(), payload)
            } else {
                cipher.decrypt(iv.into(), payload)
            }
            .map_err(|_| "AES-GCM authentication failed".to_string())
        }
        (32, 16) => {
            type Aes256Gcm16 = AesGcm<Aes256, aes_gcm::aead::generic_array::typenum::U16>;
            let cipher =
                Aes256Gcm16::new_from_slice(key).map_err(|e| format!("AES-GCM-256: {e}"))?;
            if encrypt {
                cipher.encrypt(iv.into(), payload)
            } else {
                cipher.decrypt(iv.into(), payload)
            }
            .map_err(|_| "AES-GCM authentication failed".to_string())
        }
        (klen, ivlen) => Err(format!(
            "crypto.subtle: AES-GCM unsupported key/iv lengths ({klen}/{ivlen} bytes)"
        )),
    }
}

fn aes_cbc_crypt(encrypt: bool, key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 {
        return Err(format!("crypto.subtle: AES-CBC requires a 16-byte IV (got {})", iv.len()));
    }
    macro_rules! run_cbc {
        ($cipher:ty) => {{
            if encrypt {
                let enc = cbc::Encryptor::<$cipher>::new_from_slices(key, iv)
                    .map_err(|e| format!("AES-CBC key/iv error: {e}"))?;
                let mut buf = vec![0u8; data.len() + 16];
                buf[..data.len()].copy_from_slice(data);
                let out = enc
                    .encrypt_padded_mut::<Pkcs7>(&mut buf, data.len())
                    .map_err(|_| "AES-CBC encryption failed".to_string())?;
                Ok(out.to_vec())
            } else {
                let dec = cbc::Decryptor::<$cipher>::new_from_slices(key, iv)
                    .map_err(|e| format!("AES-CBC key/iv error: {e}"))?;
                let mut buf = data.to_vec();
                dec.decrypt_padded_mut::<Pkcs7>(&mut buf)
                    .map(|out| out.to_vec())
                    .map_err(|_| "AES-CBC decryption/padding failed".to_string())
            }
        }};
    }
    match key.len() {
        16 => run_cbc!(Aes128),
        24 => run_cbc!(Aes192),
        32 => run_cbc!(Aes256),
        k => Err(format!("crypto.subtle: invalid AES-CBC key length {k} bytes")),
    }
}

fn aes_ctr_crypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 {
        return Err(format!(
            "crypto.subtle: AES-CTR requires a 16-byte counter block (got {})",
            iv.len()
        ));
    }
    let mut out = data.to_vec();
    macro_rules! run_ctr {
        ($cipher:ty) => {{
            let mut c = ctr::Ctr128BE::<$cipher>::new_from_slices(key, iv)
                .map_err(|e| format!("AES-CTR key/iv error: {e}"))?;
            c.apply_keystream(&mut out);
            Ok(out)
        }};
    }
    match key.len() {
        16 => run_ctr!(Aes128),
        24 => run_ctr!(Aes192),
        32 => run_ctr!(Aes256),
        k => Err(format!("crypto.subtle: invalid AES-CTR key length {k} bytes")),
    }
}

/// Executes a single `crypto.subtle` operation and returns JSON `{ data: "<b64>" }` or `{ error: "..." }`.
pub fn execute_subtle_json(req_json: &str) -> String {
    match execute_subtle_inner(req_json) {
        Ok(bytes) => serde_json::json!({ "data": B64.encode(bytes) }).to_string(),
        Err(err) => serde_json::json!({ "error": err }).to_string(),
    }
}

pub fn execute_subtle_inner(req_json: &str) -> Result<Vec<u8>, String> {
    let req: SubtleRequest =
        serde_json::from_str(req_json).map_err(|e| format!("crypto.subtle: bad request: {e}"))?;
    let data = b64_dec(&req.data, "data")?;

    match req.op.as_str() {
        "digest" => match req.hash.to_ascii_uppercase().as_str() {
            "SHA-1" | "SHA1" => Ok(Sha1::digest(&data).to_vec()),
            "SHA-256" | "SHA256" => Ok(Sha256::digest(&data).to_vec()),
            "SHA-384" | "SHA384" => Ok(Sha384::digest(&data).to_vec()),
            "SHA-512" | "SHA512" => Ok(Sha512::digest(&data).to_vec()),
            other => Err(format!("crypto.subtle: unsupported digest '{other}'")),
        },
        "sign" => {
            let key = b64_dec(&req.key, "key")?;
            hmac_sign_with_hash(&req.hash, &key, &data)
        }
        "pbkdf2" => {
            let key = b64_dec(&req.key, "key")?;
            let salt = b64_dec(&req.salt, "salt")?;
            let iterations = req.iterations.unwrap_or(1).max(1);
            let bits = req.length.unwrap_or(256);
            if bits == 0 || !bits.is_multiple_of(8) {
                return Err(format!("crypto.subtle: PBKDF2 length {bits} must be a positive multiple of 8"));
            }
            let mut out = vec![0u8; (bits / 8) as usize];
            match req.hash.to_ascii_uppercase().as_str() {
                "SHA-1" | "SHA1" => pbkdf2_hmac::<Sha1>(&key, &salt, iterations, &mut out),
                "SHA-256" | "SHA256" | "" => {
                    pbkdf2_hmac::<Sha256>(&key, &salt, iterations, &mut out)
                }
                "SHA-384" | "SHA384" => pbkdf2_hmac::<Sha384>(&key, &salt, iterations, &mut out),
                "SHA-512" | "SHA512" => pbkdf2_hmac::<Sha512>(&key, &salt, iterations, &mut out),
                other => return Err(format!("crypto.subtle: unsupported PBKDF2 hash '{other}'")),
            }
            Ok(out)
        }
        "encrypt" | "decrypt" => {
            let encrypt = req.op == "encrypt";
            let key = b64_dec(&req.key, "key")?;
            let iv = b64_dec(&req.iv, "iv")?;
            let aad = b64_dec(&req.aad, "aad")?;
            match req.alg.to_ascii_uppercase().as_str() {
                "AES-GCM" => {
                    aes_gcm_crypt(encrypt, &key, &iv, &aad, &data, req.tag_length.unwrap_or(128))
                }
                "AES-CBC" => aes_cbc_crypt(encrypt, &key, &iv, &data),
                "AES-CTR" => aes_ctr_crypt(&key, &iv, &data),
                other => Err(format!(
                    "crypto.subtle: cipher '{other}' is not supported (AES-GCM, AES-CBC, AES-CTR)"
                )),
            }
        }
        other => Err(format!("crypto.subtle: unsupported operation '{other}'")),
    }
}
