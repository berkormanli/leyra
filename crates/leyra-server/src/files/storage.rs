//! Object storage drivers (port of modules/files/storage.ts).
//!
//! - `disk` (default): objects under `config.storage.dir`, for the self-hosted server and the
//!   desktop app. Each key is stored as `<dir>/<sha256(key)[..2]>/<sha256(key)>` so arbitrary keys
//!   (user file names) never become file system paths.
//! - `memory`: a map in memory (tests).
//! - `s3`: MinIO or any S3-compatible service. URLs are presigned by hand (AWS SigV4, query-string
//!   auth, path-style `<endpoint>/<bucket>/<key>`); `exists`/`delete`/`healthy` use the same
//!   presigned URLs against the internal endpoint with a minimal HTTP/1.1 client.
//!
//! The Bun server always handed out presigned MinIO URLs. With `disk` and `memory` there is no
//! storage service, so the API serves the objects itself: [`Storage::presign`] returns a URL to
//! `/api/v1/files/blob` (routes/files.rs) carrying `key`, `method`, `expires` (unix seconds),
//! `type` (uploads) and an HMAC `signature` under a random per-process key. Like a presigned S3
//! URL it needs no session, only works for that key/method until it expires, and uploads must
//! send the signed content type. The JSON shapes of the file routes are unchanged.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use hmac::{Hmac, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rand::RngCore as _;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::config::StorageConfig;

/// API route that serves objects for the disk and memory drivers.
pub const BLOB_PATH: &str = "/api/v1/files/blob";

enum Driver {
    Disk(PathBuf),
    Memory(Mutex<HashMap<String, Vec<u8>>>),
    S3(S3),
}

pub struct Storage {
    driver: Driver,
    /// Signs the `/api/v1/files/blob` URLs (disk/memory).
    url_key: [u8; 32],
}

/// What a signed blob URL allows.
pub struct BlobGrant<'a> {
    pub key: &'a str,
    pub method: &'a str,
    pub expires: i64,
    pub content_type: Option<&'a str>,
}

impl Storage {
    pub fn new(config: &StorageConfig) -> anyhow::Result<Self> {
        let driver = match config.driver.as_str() {
            "disk" => Driver::Disk(config.dir.clone()),
            "memory" => Driver::Memory(Mutex::new(HashMap::new())),
            "s3" | "minio" => Driver::S3(S3::new(config)?),
            other => anyhow::bail!("unknown STORAGE_DRIVER {other:?} (disk, memory or s3)"),
        };
        let mut url_key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut url_key);
        Ok(Storage { driver, url_key })
    }

    /// Whether the API serves the objects itself (disk/memory) through [`BLOB_PATH`].
    pub fn serves_blobs(&self) -> bool {
        !matches!(self.driver, Driver::S3(_))
    }

    /// A URL the browser can `method` the object at for `expires_in` seconds. `base` is the API's
    /// public origin (e.g. `http://localhost:3000`, may be empty for a relative URL); only the
    /// disk/memory drivers use it.
    pub fn presign(&self, base: &str, key: &str, method: &str, expires_in: i64, content_type: Option<&str>) -> String {
        match &self.driver {
            Driver::S3(s3) => s3.presign(&s3.public, key, method, expires_in, chrono::Utc::now()),
            _ => {
                let expires = chrono::Utc::now().timestamp() + expires_in;
                let grant = BlobGrant { key, method, expires, content_type };
                let mut url = format!("{base}{BLOB_PATH}?key={}&method={method}&expires={expires}", enc(key));
                if let Some(t) = content_type {
                    url.push_str(&format!("&type={}", enc(t)));
                }
                url.push_str(&format!("&signature={}", self.blob_signature(&grant)));
                url
            }
        }
    }

    fn blob_signature(&self, g: &BlobGrant) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.url_key).expect("hmac key");
        mac.update(format!("{}\n{}\n{}\n{}", g.method, g.key, g.expires, g.content_type.unwrap_or("")).as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    /// Checks a blob URL's signature (constant time) and expiry.
    pub fn verify_blob(&self, grant: &BlobGrant, signature: &str) -> Result<(), &'static str> {
        let expected = self.blob_signature(grant);
        let same = expected.len() == signature.len() && expected.bytes().zip(signature.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
        if !same {
            return Err("invalid signature");
        }
        if grant.expires < chrono::Utc::now().timestamp() {
            return Err("signature expired");
        }
        Ok(())
    }

    pub async fn exists(&self, key: &str) -> anyhow::Result<bool> {
        match &self.driver {
            Driver::Disk(dir) => Ok(tokio::fs::metadata(disk_path(dir, key)).await.map(|m| m.is_file()).unwrap_or(false)),
            Driver::Memory(map) => Ok(map.lock().unwrap_or_else(|p| p.into_inner()).contains_key(key)),
            Driver::S3(s3) => match s3.request("HEAD", key).await? {
                200..=299 => Ok(true),
                404 => Ok(false),
                status => anyhow::bail!("s3 HEAD answered {status}"),
            },
        }
    }

    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        match &self.driver {
            Driver::Disk(dir) => match tokio::fs::remove_file(disk_path(dir, key)).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
            Driver::Memory(map) => {
                map.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
                Ok(())
            }
            Driver::S3(s3) => match s3.request("DELETE", key).await? {
                200..=299 | 404 => Ok(()),
                status => anyhow::bail!("s3 DELETE answered {status}"),
            },
        }
    }

    /// Stores an object (disk/memory; S3 uploads go to S3 directly).
    pub async fn put(&self, key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        match &self.driver {
            Driver::Disk(dir) => {
                let path = disk_path(dir, key);
                if let Some(parent) = path.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let tmp = path.with_extension(format!("tmp-{}", crate::db::new_id()));
                tokio::fs::write(&tmp, bytes).await?;
                if let Err(e) = tokio::fs::rename(&tmp, &path).await {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(e.into());
                }
                Ok(())
            }
            Driver::Memory(map) => {
                map.lock().unwrap_or_else(|p| p.into_inner()).insert(key.to_string(), bytes);
                Ok(())
            }
            Driver::S3(_) => anyhow::bail!("objects are uploaded to S3 directly"),
        }
    }

    /// Reads an object (disk/memory).
    pub async fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        match &self.driver {
            Driver::Disk(dir) => match tokio::fs::read(disk_path(dir, key)).await {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
            Driver::Memory(map) => Ok(map.lock().unwrap_or_else(|p| p.into_inner()).get(key).cloned()),
            Driver::S3(_) => anyhow::bail!("objects are downloaded from S3 directly"),
        }
    }

    pub async fn healthy(&self) -> bool {
        match &self.driver {
            Driver::Disk(dir) => tokio::fs::create_dir_all(dir).await.is_ok(),
            Driver::Memory(_) => true,
            Driver::S3(s3) => {
                let url = format!("{}/minio/health/live", s3.internal.origin());
                matches!(http_status(&url, "GET", Duration::from_secs(2)).await, Ok(200..=299))
            }
        }
    }
}

fn disk_path(dir: &std::path::Path, key: &str) -> PathBuf {
    let hash = hex::encode(Sha256::digest(key.as_bytes()));
    dir.join(&hash[..2]).join(hash)
}

/// Query-string encoding (RFC 3986 unreserved characters kept).
const QUERY: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
/// Path encoding for S3 keys: like [`QUERY`] but `/` is kept.
const PATH: &AsciiSet = &QUERY.remove(b'/');

fn enc(s: &str) -> String {
    utf8_percent_encode(s, QUERY).to_string()
}

// ---------------------------------------------------------------------------------------------
// S3 (SigV4 presigned URLs)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Endpoint {
    https: bool,
    /// `host[:port]` as sent in the Host header (default ports left out).
    authority: String,
    host: String,
    port: u16,
}

impl Endpoint {
    fn parse(url: &str) -> anyhow::Result<Endpoint> {
        let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            anyhow::bail!("storage endpoint must start with http:// or https:// ({url})")
        };
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() {
            anyhow::bail!("storage endpoint has no host ({url})");
        }
        let default_port = if https { 443 } else { 80 };
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (h, p) = v6.split_once(']').ok_or_else(|| anyhow::anyhow!("bad storage endpoint ({url})"))?;
            (format!("[{h}]"), p.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default_port))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse().map_err(|_| anyhow::anyhow!("bad port in storage endpoint ({url})"))?),
                None => (authority.to_string(), default_port),
            }
        };
        let authority = if port == default_port { host.clone() } else { format!("{host}:{port}") };
        Ok(Endpoint { https, authority, host, port })
    }

    fn origin(&self) -> String {
        format!("{}://{}", if self.https { "https" } else { "http" }, self.authority)
    }
}

struct S3 {
    internal: Endpoint,
    /// Signed URLs must be signed for the host the browser will call.
    public: Endpoint,
    access_key: String,
    secret_key: String,
    bucket: String,
    region: String,
}

impl S3 {
    fn new(c: &StorageConfig) -> anyhow::Result<S3> {
        Ok(S3 {
            internal: Endpoint::parse(&c.endpoint)?,
            public: Endpoint::parse(&c.public_endpoint)?,
            access_key: c.access_key.clone(),
            secret_key: c.secret_key.clone(),
            bucket: c.bucket.clone(),
            region: c.region.clone(),
        })
    }

    fn presign(&self, endpoint: &Endpoint, key: &str, method: &str, expires_in: i64, now: chrono::DateTime<chrono::Utc>) -> String {
        let path = format!("/{}/{}", utf8_percent_encode(&self.bucket, PATH), utf8_percent_encode(key, PATH));
        let query = sigv4_query(method, &endpoint.authority, &path, &self.region, &self.access_key, &self.secret_key, now, expires_in);
        format!("{}{path}?{query}", endpoint.origin())
    }

    /// `method` on the object through the internal endpoint; returns the HTTP status.
    async fn request(&self, method: &str, key: &str) -> anyhow::Result<u16> {
        let url = self.presign(&self.internal, key, method, 60, chrono::Utc::now());
        http_status(&url, method, Duration::from_secs(10)).await
    }
}

fn hmac_sha256(key: &[u8], data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("hmac key");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// The query string of a SigV4 presigned URL (`X-Amz-*` parameters, signature last), signing only
/// the `host` header and an unsigned payload.
#[allow(clippy::too_many_arguments)]
fn sigv4_query(method: &str, host: &str, path: &str, region: &str, access_key: &str, secret_key: &str, now: chrono::DateTime<chrono::Utc>, expires_in: i64) -> String {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = &amz_date[..8];
    let scope = format!("{date}/{region}/s3/aws4_request");
    // Already sorted by name.
    let params = [
        ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_string()),
        ("X-Amz-Credential", format!("{access_key}/{scope}")),
        ("X-Amz-Date", amz_date.clone()),
        ("X-Amz-Expires", expires_in.clamp(1, 604_800).to_string()),
        ("X-Amz-SignedHeaders", "host".to_string()),
    ];
    let query = params.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let canonical = format!("{method}\n{path}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", hex::encode(Sha256::digest(canonical.as_bytes())));
    let k_date = hmac_sha256(format!("AWS4{secret_key}").as_bytes(), date);
    let k_region = hmac_sha256(&k_date, region);
    let k_service = hmac_sha256(&k_region, "s3");
    let k_signing = hmac_sha256(&k_service, "aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, &to_sign));
    format!("{query}&X-Amz-Signature={signature}")
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Sends a body-less HTTP/1.1 request and returns the response status.
async fn http_status(url: &str, method: &str, timeout: Duration) -> anyhow::Result<u16> {
    let endpoint = Endpoint::parse(url)?;
    let scheme_len = if endpoint.https { 8 } else { 7 };
    let path = url[scheme_len..].find('/').map(|i| &url[scheme_len + i..]).unwrap_or("/");
    tokio::time::timeout(timeout, async {
        let tcp = tokio::net::TcpStream::connect((endpoint.host.trim_start_matches('[').trim_end_matches(']'), endpoint.port)).await?;
        let mut stream: Box<dyn Stream> =
            if endpoint.https { Box::new(crate::mail::tls_connect(&endpoint.host, tcp).await?) } else { Box::new(tcp) };
        let request = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n", endpoint.authority);
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;
        let mut head = Vec::new();
        let mut buf = [0u8; 512];
        while !head.windows(2).any(|w| w == b"\r\n") {
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
        }
        let line = String::from_utf8_lossy(&head);
        line.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).ok_or_else(|| anyhow::anyhow!("bad HTTP response from {}", endpoint.authority))
    })
    .await
    .map_err(|_| anyhow::anyhow!("storage request timed out"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigv4_matches_aws_example() {
        // "Authenticating Requests: Using Query Parameters" example from the AWS S3 docs.
        let now = chrono::DateTime::parse_from_rfc3339("2013-05-24T00:00:00Z").unwrap().with_timezone(&chrono::Utc);
        let q = sigv4_query("GET", "examplebucket.s3.amazonaws.com", "/test.txt", "us-east-1", "AKIAIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", now, 86400);
        assert!(q.ends_with("X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"), "{q}");
        assert!(q.contains("X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request"));
    }

    #[test]
    fn endpoints() {
        let e = Endpoint::parse("http://minio:9000").unwrap();
        assert_eq!((e.authority.as_str(), e.port, e.https), ("minio:9000", 9000, false));
        let e = Endpoint::parse("https://s3.example.com/").unwrap();
        assert_eq!((e.authority.as_str(), e.port), ("s3.example.com", 443));
        assert!(Endpoint::parse("minio:9000").is_err());
    }

    fn config(driver: &str, dir: PathBuf) -> StorageConfig {
        StorageConfig {
            driver: driver.into(),
            dir,
            endpoint: "http://localhost:9000".into(),
            public_endpoint: "http://files.example.com".into(),
            access_key: "minio".into(),
            secret_key: "minio123".into(),
            bucket: "files".into(),
            region: "us-east-1".into(),
            expires_in_seconds: 600,
            max_upload_bytes: 1024,
            orphan_ttl_seconds: 60,
        }
    }

    #[tokio::test]
    async fn disk_and_memory_round_trip() {
        let dir = std::env::temp_dir().join(format!("leyra-storage-{}", crate::db::new_id()));
        for driver in ["disk", "memory"] {
            let s = Storage::new(&config(driver, dir.clone())).unwrap();
            let key = "ws/abc/../../report final.pdf";
            assert!(!s.exists(key).await.unwrap());
            s.put(key, b"hello".to_vec()).await.unwrap();
            assert!(s.exists(key).await.unwrap());
            assert_eq!(s.get(key).await.unwrap().as_deref(), Some(&b"hello"[..]));
            s.delete(key).await.unwrap();
            s.delete(key).await.unwrap();
            assert!(!s.exists(key).await.unwrap());
            assert!(s.healthy().await);

            let url = s.presign("http://api", key, "PUT", 600, Some("application/pdf"));
            assert!(url.starts_with("http://api/api/v1/files/blob?key=ws%2Fabc%2F..%2F..%2Freport%20final.pdf&method=PUT&expires="), "{url}");
            let sig = url.rsplit("signature=").next().unwrap();
            let expires: i64 = url.split("expires=").nth(1).unwrap().split('&').next().unwrap().parse().unwrap();
            let grant = BlobGrant { key, method: "PUT", expires, content_type: Some("application/pdf") };
            assert!(s.verify_blob(&grant, sig).is_ok());
            assert!(s.verify_blob(&BlobGrant { method: "GET", ..grant }, sig).is_err());
            let old = BlobGrant { key, method: "PUT", expires: 1, content_type: Some("application/pdf") };
            assert_eq!(s.verify_blob(&old, &s.blob_signature(&old)), Err("signature expired"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn s3_presigns_for_the_public_endpoint() {
        let s = Storage::new(&config("s3", PathBuf::new())).unwrap();
        let url = s.presign("http://ignored", "ws/id/a b.txt", "GET", 600, None);
        assert!(url.starts_with("http://files.example.com/files/ws/id/a%20b.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&"), "{url}");
        assert!(url.contains("X-Amz-Expires=600"));
        assert!(!s.serves_blobs());
    }

    /// Against a real MinIO (CI's `bun-services` job sets `LEYRA_TEST_S3_ENDPOINT`, with
    /// infra/docker-compose.yml's credentials and bucket): a browser uploads and downloads through
    /// the signed URLs, the server sees and deletes the object, a changed signature is refused.
    #[tokio::test]
    async fn s3_driver_works_against_minio() {
        let Ok(endpoint) = std::env::var("LEYRA_TEST_S3_ENDPOINT") else { return };
        let mut c = config("s3", PathBuf::new());
        c.endpoint = endpoint.clone();
        c.public_endpoint = endpoint;
        let s = Storage::new(&c).unwrap();
        assert!(s.healthy().await);
        let key = format!("ws/{}/a b.txt", crate::db::new_id());
        assert!(!s.exists(&key).await.unwrap());
        let put = s.presign("", &key, "PUT", 60, Some("text/plain"));
        let get = s.presign("", &key, "GET", 60, None);
        let status = tokio::task::spawn_blocking(move || ureq::put(&put).set("content-type", "text/plain").send_bytes(b"hello minio").map(|r| r.status()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status, 200);
        assert!(s.exists(&key).await.unwrap());
        let (body, refused) = tokio::task::spawn_blocking(move || {
            let body = ureq::get(&get).call().unwrap().into_string().unwrap();
            let bad = get.replace("X-Amz-Signature=", "X-Amz-Signature=0");
            let refused = matches!(ureq::get(&bad).call(), Err(ureq::Error::Status(403, _)));
            (body, refused)
        })
        .await
        .unwrap();
        assert_eq!(body, "hello minio");
        assert!(refused, "a changed signature must be refused");
        s.delete(&key).await.unwrap();
        assert!(!s.exists(&key).await.unwrap());
    }
}
