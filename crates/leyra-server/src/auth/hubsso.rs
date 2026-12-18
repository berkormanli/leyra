//! Pulsar Hub sign-in assertions (port of modules/auth/hubsso.ts, itself a port of
//! pulsar-hub-api/internal/hubsso/hubsso.go: keep the three in step).
//!
//! The Hub's gateway adds `X-Pulsar-Hub-Assertion` to every request it forwards to a product. The
//! value is `<payload>.<signature>`: payload is base64url (no padding) JSON ([`Assertion`]),
//! signature is lowercase hex HMAC-SHA256 of the payload string with the secret the Hub and the
//! product share (LEYRA_HUB_SSO_SECRET). Trusted only with that secret set, and only for the
//! audience that is the product's own id ("leyra").

use base64::Engine as _;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

/// The request header the gateway sets.
pub const HUB_ASSERTION_HEADER: &str = "X-Pulsar-Hub-Assertion";

/// How long an assertion is valid after it was issued, in seconds.
pub const MAX_AGE_SECONDS: i64 = 120;

/// Who is signed in to the Hub. Field order matches the Go struct (and so its JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    /// Always "pulsar-hub".
    pub iss: String,
    /// The product id, e.g. "leyra".
    pub aud: String,
    /// Stable id at the identity provider.
    pub sub: String,
    pub email: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
    /// The Hub's suggestion for a new member: "admin" for the Hub admin group, otherwise "member".
    pub role: String,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSsoError {
    Missing,
    Invalid,
    Expired,
    Audience,
}

impl HubSsoError {
    pub fn kind(self) -> &'static str {
        match self {
            HubSsoError::Missing => "missing",
            HubSsoError::Invalid => "invalid",
            HubSsoError::Expired => "expired",
            HubSsoError::Audience => "audience",
        }
    }
}

impl std::fmt::Display for HubSsoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            HubSsoError::Missing => "hubsso: no assertion",
            HubSsoError::Invalid => "hubsso: invalid assertion",
            HubSsoError::Expired => "hubsso: assertion expired",
            HubSsoError::Audience => "hubsso: assertion is for another product",
        })
    }
}

impl std::error::Error for HubSsoError {}

/// Lenient base64url decoding, like Node's `Buffer.from(s, "base64url")`.
const B64URL: GeneralPurpose =
    GeneralPurpose::new(&URL_SAFE, GeneralPurposeConfig::new().with_encode_padding(false).with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true));

fn mac(secret: &[u8], payload: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    m.update(payload.as_bytes());
    hex::encode(m.finalize().into_bytes())
}

/// JSON like Go's encoding/json: `<`, `>`, `&` and U+2028/U+2029 are \u-escaped (they only occur
/// inside strings, so a plain replace is safe).
fn go_json(value: &impl Serialize) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Returns the header value for `a` (iss is always set to "pulsar-hub"; empty groups are left out).
pub fn sign(secret: &[u8], a: &Assertion) -> Result<String, &'static str> {
    if secret.is_empty() {
        return Err("hubsso: empty secret");
    }
    let mut ordered = a.clone();
    ordered.iss = "pulsar-hub".into();
    if ordered.groups.as_ref().is_some_and(Vec::is_empty) {
        ordered.groups = None;
    }
    let payload = B64URL.encode(go_json(&ordered));
    let sig = mac(secret, &payload);
    Ok(format!("{payload}.{sig}"))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// JS `typeof v === "number" && Number.isFinite(v)` then `Math.trunc`; anything else is 0.
fn int_field(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_f64).filter(|f| f.is_finite()).map(|f| f.trunc() as i64).unwrap_or(0)
}

/// Checks `value` and returns its assertion for `audience`. `now_ms` is the current time in
/// milliseconds since the epoch.
pub fn verify(secret: &[u8], audience: &str, value: Option<&str>, now_ms: i64) -> Result<Assertion, HubSsoError> {
    let value = value.filter(|v| !v.is_empty()).ok_or(HubSsoError::Missing)?;
    if secret.is_empty() {
        return Err(HubSsoError::Invalid);
    }
    let (payload, sig) = value.split_once('.').ok_or(HubSsoError::Invalid)?;
    if !constant_time_eq(sig.as_bytes(), mac(secret, payload).as_bytes()) {
        return Err(HubSsoError::Invalid);
    }
    if !payload.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(HubSsoError::Invalid);
    }
    let bytes = B64URL.decode(payload).map_err(|_| HubSsoError::Invalid)?;
    let a: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes)).map_err(|_| HubSsoError::Invalid)?;
    let Value::Object(a) = a else { return Err(HubSsoError::Invalid) };
    let email = match a.get("email") {
        Some(Value::String(e)) if !e.is_empty() => e.clone(),
        _ => return Err(HubSsoError::Invalid),
    };
    if a.get("iss").and_then(Value::as_str) != Some("pulsar-hub") {
        return Err(HubSsoError::Invalid);
    }
    if a.get("aud").and_then(Value::as_str) != Some(audience) {
        return Err(HubSsoError::Audience);
    }
    let iat = int_field(a.get("iat"));
    let exp = int_field(a.get("exp"));
    let t = now_ms.div_euclid(1000);
    if exp < t || iat > t + 60 || exp - iat > MAX_AGE_SECONDS {
        return Err(HubSsoError::Expired);
    }
    let string = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    Ok(Assertion {
        iss: "pulsar-hub".into(),
        aud: audience.into(),
        sub: string("sub"),
        email: email.trim().to_lowercase(),
        name: string("name"),
        groups: a.get("groups").and_then(Value::as_array).map(|g| g.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
        role: string("role"),
        iat,
        exp,
    })
}

/// Verifies the assertion on a request's headers.
pub fn from_headers(headers: &axum::http::HeaderMap, secret: &[u8], audience: &str, now_ms: i64) -> Result<Assertion, HubSsoError> {
    let value = headers.get(HUB_ASSERTION_HEADER).and_then(|v| v.to_str().ok());
    verify(secret, audience, value, now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Produced by pulsar-hub-api's Go hubsso.Sign with secret "devsecret".
    const GO_VECTOR: &str = "eyJpc3MiOiJwdWxzYXItaHViIiwiYXVkIjoibGV5cmEiLCJzdWIiOiJzdWItMSIsImVtYWlsIjoiQmVya0BQdWxzYXIuVGVzdCAiLCJuYW1lIjoiQmVyayDDliIsImdyb3VwcyI6WyJkZXYiLCJodWItYWRtaW5zIl0sInJvbGUiOiJhZG1pbiIsImlhdCI6MTcwMDAwMDAwMCwiZXhwIjoxNzAwMDAwMTIwfQ.787f8881cf2854c347d21ffb7b98d3ccca7d83d80b444be78c8a3090b04371fd";
    const GO_VECTOR_NO_GROUPS: &str = "eyJpc3MiOiJwdWxzYXItaHViIiwiYXVkIjoibGV5cmEiLCJzdWIiOiJzMiIsImVtYWlsIjoiYUBiLmMiLCJuYW1lIjoiIiwicm9sZSI6Im1lbWJlciIsImlhdCI6MTcwMDAwMDAwMCwiZXhwIjoxNzAwMDAwMDYwfQ.c75cf1562097f3815489dd7efeda9148564e27105a61221da5f9578c93204bf0";
    const AT: i64 = 1_700_000_030_000;

    fn a(aud: &str, sub: &str, email: &str, name: &str, groups: Option<Vec<&str>>, role: &str, iat: i64, exp: i64) -> Assertion {
        Assertion {
            iss: String::new(),
            aud: aud.into(),
            sub: sub.into(),
            email: email.into(),
            name: name.into(),
            groups: groups.map(|g| g.into_iter().map(String::from).collect()),
            role: role.into(),
            iat,
            exp,
        }
    }

    fn kind(r: Result<Assertion, HubSsoError>) -> &'static str {
        r.map(|_| "ok").unwrap_or_else(HubSsoError::kind)
    }

    #[test]
    fn accepts_go_vector() {
        let got = verify(b"devsecret", "leyra", Some(GO_VECTOR), AT).unwrap();
        assert_eq!(got.iss, "pulsar-hub");
        assert_eq!(got.sub, "sub-1");
        assert_eq!(got.email, "berk@pulsar.test");
        assert_eq!(got.name, "Berk Ö");
        assert_eq!(got.role, "admin");
        assert_eq!((got.iat, got.exp), (1700000000, 1700000120));
        assert_eq!(got.groups, Some(vec!["dev".to_string(), "hub-admins".to_string()]));
    }

    #[test]
    fn signs_like_go() {
        let v = sign(b"devsecret", &a("leyra", "sub-1", "Berk@Pulsar.Test ", "Berk Ö", Some(vec!["dev", "hub-admins"]), "admin", 1700000000, 1700000120)).unwrap();
        assert_eq!(v, GO_VECTOR);
        let v = sign(b"devsecret", &a("leyra", "s2", "a@b.c", "", None, "member", 1700000000, 1700000060)).unwrap();
        assert_eq!(v, GO_VECTOR_NO_GROUPS);
        let v = sign(b"k", &a("leyra", "", "<&>", "", None, "", 1, 2)).unwrap();
        let expected = B64URL.encode(r#"{"iss":"pulsar-hub","aud":"leyra","sub":"","email":"\u003c\u0026\u003e","name":"","role":"","iat":1,"exp":2}"#);
        assert_eq!(v.split('.').next().unwrap(), expected);
        assert!(sign(b"", &a("leyra", "", "a@b.c", "", None, "", 1, 2)).is_err());
    }

    #[test]
    fn refuses_bad_assertions() {
        assert_eq!(kind(verify(b"devsecret", "leyra", Some(""), AT)), "missing");
        assert_eq!(kind(verify(b"devsecret", "leyra", None, AT)), "missing");
        assert_eq!(kind(verify(b"", "leyra", Some(GO_VECTOR), AT)), "invalid");
        assert_eq!(kind(verify(b"other", "leyra", Some(GO_VECTOR), AT)), "invalid");
        let forged = format!("{}0", &GO_VECTOR[..GO_VECTOR.len() - 1]);
        assert_eq!(kind(verify(b"devsecret", "leyra", Some(&forged), AT)), "invalid");
        assert_eq!(kind(verify(b"devsecret", "leyra", Some("no-dot"), AT)), "invalid");
        assert_eq!(kind(verify(b"devsecret", "workdeck", Some(GO_VECTOR), AT)), "audience");
        assert_eq!(kind(verify(b"devsecret", "leyra", Some(GO_VECTOR), 1_700_000_121_000)), "expired");
        assert_eq!(kind(verify(b"devsecret", "leyra", Some(GO_VECTOR), 1_699_999_939_000)), "expired");
        assert_eq!(kind(verify(b"devsecret", "leyra", Some(GO_VECTOR), 1_699_999_940_000)), "ok");
        let long = sign(b"s", &a("leyra", "", "a@b.c", "", None, "member", 1700000000, 1700000121)).unwrap();
        assert_eq!(kind(verify(b"s", "leyra", Some(&long), AT)), "expired");
        let no_email = sign(b"s", &a("leyra", "", "", "", None, "member", 1700000000, 1700000060)).unwrap();
        assert_eq!(kind(verify(b"s", "leyra", Some(&no_email), AT)), "invalid");
        let payload = B64URL.encode(r#"{"iss":"someone","aud":"leyra","email":"a@b.c","iat":1700000000,"exp":1700000060}"#);
        let wrong_issuer = format!("{payload}.{}", mac(b"s", &payload));
        assert_eq!(kind(verify(b"s", "leyra", Some(&wrong_issuer), AT)), "invalid");
    }

    #[test]
    fn reads_header() {
        let now = chrono::Utc::now().timestamp();
        let value = sign(b"k", &a("leyra", "x", " Mixed@Case.io", "M", None, "member", now, now + 120)).unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(HUB_ASSERTION_HEADER, value.parse().unwrap());
        assert_eq!(from_headers(&headers, b"k", "leyra", chrono::Utc::now().timestamp_millis()).unwrap().email, "mixed@case.io");
    }
}
