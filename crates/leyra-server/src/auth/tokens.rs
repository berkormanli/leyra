//! JWT access tokens (HS256, same claims as the `jose` tokens) and opaque refresh/magic tokens.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use hmac::{Hmac, Mac};
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessClaims {
    pub email: String,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub sub: String,
    pub iat: i64,
    pub exp: i64,
}

fn mac(secret: &str) -> Hmac<Sha256> {
    Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length")
}

pub fn sign_access_token(secret: &str, ttl_seconds: i64, user_id: &str, email: &str, name: Option<&str>) -> String {
    let now = chrono::Utc::now().timestamp();
    let claims = AccessClaims { email: email.into(), name: name.map(str::to_string), kind: "access".into(), sub: user_id.into(), iat: now, exp: now + ttl_seconds };
    let header = B64URL.encode(br#"{"alg":"HS256"}"#);
    let payload = B64URL.encode(serde_json::to_vec(&claims).expect("claims serialize"));
    let signing_input = format!("{header}.{payload}");
    let mut m = mac(secret);
    m.update(signing_input.as_bytes());
    let sig = B64URL.encode(m.finalize().into_bytes());
    format!("{signing_input}.{sig}")
}

pub fn verify_access_token(secret: &str, token: &str) -> Result<AccessClaims, &'static str> {
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err("malformed token");
    };
    let header: serde_json::Value = serde_json::from_slice(&B64URL.decode(h).map_err(|_| "bad header")?).map_err(|_| "bad header")?;
    if header["alg"] != "HS256" {
        return Err("unexpected alg");
    }
    let sig = B64URL.decode(s).map_err(|_| "bad signature")?;
    let mut m = mac(secret);
    m.update(format!("{h}.{p}").as_bytes());
    m.verify_slice(&sig).map_err(|_| "bad signature")?;
    let claims: AccessClaims = serde_json::from_slice(&B64URL.decode(p).map_err(|_| "bad payload")?).map_err(|_| "bad payload")?;
    if claims.kind != "access" {
        return Err("invalid token type");
    }
    if claims.exp <= chrono::Utc::now().timestamp() {
        return Err("expired");
    }
    Ok(claims)
}

/// Opaque random token (refresh tokens, magic links). Only its hash is stored.
pub fn create_opaque_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    B64URL.encode(bytes)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let t = sign_access_token("s3cret", 60, "u1", "a@b.c", Some("A"));
        let c = verify_access_token("s3cret", &t).unwrap();
        assert_eq!(c.sub, "u1");
        assert!(verify_access_token("other", &t).is_err());
        assert!(verify_access_token("s3cret", &sign_access_token("s3cret", -1, "u1", "a@b.c", None)).is_err());
    }
}
