// SPDX-License-Identifier: AGPL-3.0-only
//! 版本号同时确定派生参数。盐和随机数每次独立生成，文件头参与认证。
use egress::Result;
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::num::NonZeroU32;
use zeroize::Zeroizing;

const OLD: &[u8] = b"RabSouSettings\x01";
const FORMAT: &[u8] = b"RabSouSettings\x02";
const SALT: usize = 16;
const HEAD: usize = FORMAT.len() + SALT + aead::NONCE_LEN;
pub(super) const MAX: usize = 4 * 1024 * 1024;
const ENCRYPT: &str = "无法加密设置";
const INVALID: &str = "备份密码错误，或文件已损坏";
const VERSION: &str = "请选择有效的兔搜设置备份，或检查备份版本";

fn key(header: &[u8], password: &str) -> Result<(LessSafeKey, Nonce)> {
    let mut raw = Zeroizing::new([0u8; 32]);
    let (salt, nonce) = header[FORMAT.len()..].split_at(SALT);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        &mut *raw,
    );
    Ok((
        LessSafeKey::new(UnboundKey::new(&aead::AES_256_GCM, &*raw).map_err(|_| ENCRYPT)?),
        Nonce::try_assume_unique_for_key(nonce).map_err(|_| INVALID)?,
    ))
}

pub(super) fn seal(bytes: Zeroizing<Vec<u8>>, password: &str) -> Result<Vec<u8>> {
    encode(bytes, password, FORMAT)
}

fn encode(mut bytes: Zeroizing<Vec<u8>>, password: &str, format: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() + HEAD + aead::AES_256_GCM.tag_len() > MAX {
        return Err("备份超过 4 MB，请减少项目路径后再试");
    }
    let mut header = [0u8; HEAD];
    header[..FORMAT.len()].copy_from_slice(format);
    SystemRandom::new()
        .fill(&mut header[FORMAT.len()..])
        .map_err(|_| ENCRYPT)?;
    let (key, nonce) = key(&header, password)?;
    key.seal_in_place_append_tag(nonce, Aad::from(&header), &mut *bytes)
        .map_err(|_| ENCRYPT)?;
    Ok([header.as_slice(), bytes.as_slice()].concat())
}

pub(super) fn check(bytes: &[u8]) -> Result<()> {
    if bytes.len() <= HEAD + aead::AES_256_GCM.tag_len()
        || bytes.len() > MAX
        || !(bytes.starts_with(FORMAT) || bytes.starts_with(OLD))
    {
        return Err(VERSION);
    }
    Ok(())
}

pub(super) fn open(bytes: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    check(bytes)?;
    let (header, body) = bytes.split_at(HEAD);
    let mut plain = Zeroizing::new(body.to_vec());
    let (key, nonce) = key(header, password)?;
    let size = key
        .open_in_place(nonce, Aad::from(header), &mut plain)
        .map_err(|_| INVALID)?
        .len();
    plain.truncate(size);
    Ok(plain)
}

#[cfg(test)]
pub(super) fn legacy(bytes: Zeroizing<Vec<u8>>, password: &str) -> Result<Vec<u8>> {
    encode(bytes, password, OLD)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_roundtrip_and_tamper_rejection() {
        let value = b"synthetic credential";
        let encode = || seal(Zeroizing::new(value.to_vec()), "仅用于单元测试的口令").unwrap();
        let legacy =
            super::encode(Zeroizing::new(value.to_vec()), "仅用于单元测试的口令", OLD).unwrap();
        assert_eq!(
            open(&legacy, "仅用于单元测试的口令").unwrap().as_slice(),
            value
        );
        let mut bytes = encode();
        assert!(bytes != encode());
        assert!(!bytes.windows(value.len()).any(|part| part == value));
        assert!(open(&bytes, "仅用于单元测试的口令").unwrap().as_slice() == value);
        assert!(open(&bytes, "输入了错误的口令").is_err());
        bytes[HEAD] ^= 1;
        assert!(open(&bytes, "仅用于单元测试的口令").is_err());
        bytes[0] ^= 1;
        assert!(check(&bytes).is_err());
        assert!(check(&bytes[..HEAD]).is_err());
        assert!(check(&vec![0; MAX + 1]).is_err());
    }
}
