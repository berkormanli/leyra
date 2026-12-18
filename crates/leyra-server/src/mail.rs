//! Outgoing mail (port of modules/mail/mailer.ts + smtp.ts). Without SMTP_HOST, or in tests, mails
//! go to the in-memory outbox; otherwise they are delivered with the small SMTP client below.
//!
//! SMTP: plain SMTP to a local relay such as MailHog; implicit TLS with `SMTP_SECURE` (port 465);
//! AUTH PLAIN when SMTP_USER is set. Beyond the Bun client: when credentials are set on a
//! non-TLS connection and the server offers STARTTLS (port 587), the connection is upgraded
//! before AUTH, so the password never goes out in clear text. TLS is rustls (ring) with the
//! webpki root certificates.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::ring, pki_types::ServerName};

use crate::config::MailConfig;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

pub struct Mailer {
    /// Sent mails kept in memory (no SMTP configured, or tests).
    pub outbox: Mutex<Vec<Mail>>,
}

impl Mailer {
    pub fn new(_config: &MailConfig) -> Self {
        Mailer { outbox: Mutex::new(Vec::new()) }
    }

    pub fn outbox(&self) -> Vec<Mail> {
        self.outbox.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn clear_outbox(&self) {
        self.outbox.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

/// Sends (or, without SMTP_HOST / in tests, keeps in the outbox) a message. Never fails the caller.
pub async fn send_mail(state: &AppState, mail: Mail) {
    let config = &state.config;
    if config.is_test || config.mail.host.is_empty() {
        if !config.is_test {
            crate::logger::info("mail (no SMTP configured)", serde_json::json!({ "to": mail.to, "subject": mail.subject, "text": mail.text }));
        }
        state.mailer.outbox.lock().unwrap_or_else(|p| p.into_inner()).push(mail);
        return;
    }
    let m = &config.mail;
    let opts = SmtpOptions {
        host: m.host.clone(),
        port: m.port,
        secure: m.secure,
        user: Some(m.user.clone()).filter(|u| !u.is_empty()),
        pass: m.pass.clone(),
        timeout: Duration::from_secs(5),
    };
    if let Err(err) = send_smtp(&opts, &m.from, &mail).await {
        crate::logger::error("mail delivery failed", serde_json::json!({ "to": mail.to, "error": err.to_string() }));
    }
}

// ---------------------------------------------------------------------------------------------
// TLS (shared with the S3 storage driver)
// ---------------------------------------------------------------------------------------------

fn tls_config() -> anyhow::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(c) = CONFIG.get() {
        return Ok(c.clone());
    }
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Deprecated only for lacking post-quantum key exchange (that needs aws-lc-rs, whose build
    // wants cmake/NASM); classic ECDHE is fine for SMTP and S3.
    #[allow(deprecated)]
    let provider = ring::default_provider();
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// Client TLS handshake over `tcp`, verifying the certificate for `host`.
pub(crate) async fn tls_connect(host: &str, tcp: TcpStream) -> anyhow::Result<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.trim_start_matches('[').trim_end_matches(']').to_string())?;
    Ok(TlsConnector::from(tls_config()?).connect(name, tcp).await?)
}

// ---------------------------------------------------------------------------------------------
// SMTP client
// ---------------------------------------------------------------------------------------------

pub struct SmtpOptions {
    pub host: String,
    pub port: u16,
    /// Implicit TLS from the first byte (usually port 465).
    pub secure: bool,
    /// When set, the client logs in with AUTH PLAIN after EHLO.
    pub user: Option<String>,
    pub pass: String,
    /// Per read/write.
    pub timeout: Duration,
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
    Closed,
}

struct Session {
    conn: Conn,
    buf: Vec<u8>,
    timeout: Duration,
}

impl Session {
    async fn write(&mut self, line: &str) -> anyhow::Result<()> {
        let data = format!("{line}\r\n");
        let fut = async {
            match &mut self.conn {
                Conn::Plain(s) => s.write_all(data.as_bytes()).await,
                Conn::Tls(s) => s.write_all(data.as_bytes()).await,
                Conn::Closed => Err(std::io::ErrorKind::NotConnected.into()),
            }
        };
        tokio::time::timeout(self.timeout, fut).await.map_err(|_| anyhow::anyhow!("smtp timeout"))??;
        Ok(())
    }

    async fn read_line(&mut self) -> anyhow::Result<String> {
        loop {
            if let Some(i) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let line = String::from_utf8_lossy(&self.buf[..i]).into_owned();
                self.buf.drain(..i + 2);
                return Ok(line);
            }
            let mut chunk = [0u8; 1024];
            let fut = async {
                match &mut self.conn {
                    Conn::Plain(s) => s.read(&mut chunk).await,
                    Conn::Tls(s) => s.read(&mut chunk).await,
                    Conn::Closed => Err(std::io::ErrorKind::NotConnected.into()),
                }
            };
            let n = tokio::time::timeout(self.timeout, fut).await.map_err(|_| anyhow::anyhow!("smtp timeout"))??;
            if n == 0 {
                anyhow::bail!("smtp connection closed early");
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Reads one (possibly multi-line) reply; fails on codes >= 400. Returns its lines.
    async fn reply(&mut self) -> anyhow::Result<Vec<String>> {
        let mut lines = Vec::new();
        loop {
            let line = self.read_line().await?;
            let more = line.len() > 3 && line.as_bytes()[3] == b'-' && line.as_bytes()[..3].iter().all(u8::is_ascii_digit);
            lines.push(line);
            if !more {
                break;
            }
        }
        let last = lines.last().cloned().unwrap_or_default();
        let code: u16 = last.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
        if code >= 400 || code == 0 {
            anyhow::bail!("smtp error: {last}");
        }
        Ok(lines)
    }

    async fn command(&mut self, line: &str) -> anyhow::Result<Vec<String>> {
        self.write(line).await?;
        self.reply().await
    }
}

fn extract_address(value: &str) -> String {
    match (value.find('<'), value.rfind('>')) {
        (Some(a), Some(b)) if b > a + 1 => value[a + 1..b].to_string(),
        _ => value.trim().to_string(),
    }
}

fn sanitize_header(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_break = false;
    for c in value.chars() {
        if c == '\r' || c == '\n' {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else {
            out.push(c);
            in_break = false;
        }
    }
    out
}

/// RFC 2047 encoded-word for non-ASCII header text.
fn encode_header(value: &str) -> String {
    let clean = sanitize_header(value);
    if clean.is_ascii() { clean } else { format!("=?UTF-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(clean)) }
}

/// CRLF line endings and dot-stuffing (`^\.` → `..`).
fn body_text(text: &str) -> String {
    text.replace("\r\n", "\n").split('\n').map(|l| if l.starts_with('.') { format!(".{l}") } else { l.to_string() }).collect::<Vec<_>>().join("\r\n")
}

fn message(from: &str, mail: &Mail) -> String {
    let mut lines = vec![
        format!("From: {}", sanitize_header(from)),
        format!("To: {}", sanitize_header(&mail.to)),
        format!("Subject: {}", encode_header(&mail.subject)),
        "MIME-Version: 1.0".into(),
    ];
    match &mail.html {
        None => {
            lines.push("Content-Type: text/plain; charset=utf-8".into());
            lines.push("Content-Transfer-Encoding: 8bit".into());
            lines.push(String::new());
            lines.push(body_text(&mail.text));
        }
        Some(html) => {
            let boundary = format!("leyra-{}", crate::db::new_id());
            lines.push(format!("Content-Type: multipart/alternative; boundary=\"{boundary}\""));
            lines.push(String::new());
            for (kind, content) in [("plain", &mail.text), ("html", html)] {
                lines.push(format!("--{boundary}"));
                lines.push(format!("Content-Type: text/{kind}; charset=utf-8"));
                lines.push("Content-Transfer-Encoding: 8bit".into());
                lines.push(String::new());
                lines.push(body_text(content));
            }
            lines.push(format!("--{boundary}--"));
        }
    }
    lines.join("\r\n")
}

/// Delivers `mail` from `from` over SMTP.
pub async fn send_smtp(opts: &SmtpOptions, from: &str, mail: &Mail) -> anyhow::Result<()> {
    let tcp = tokio::time::timeout(opts.timeout, TcpStream::connect((opts.host.as_str(), opts.port))).await.map_err(|_| anyhow::anyhow!("smtp timeout"))??;
    let conn = if opts.secure {
        Conn::Tls(Box::new(tokio::time::timeout(opts.timeout, tls_connect(&opts.host, tcp)).await.map_err(|_| anyhow::anyhow!("smtp timeout"))??))
    } else {
        Conn::Plain(tcp)
    };
    let mut s = Session { conn, buf: Vec::new(), timeout: opts.timeout };
    s.reply().await?;
    let mut ehlo = s.command("EHLO leyra.local").await?;
    let offers_starttls = ehlo.iter().any(|l| l.get(4..).is_some_and(|cap| cap.trim().eq_ignore_ascii_case("STARTTLS")));
    if opts.user.is_some() && !opts.secure && offers_starttls {
        s.command("STARTTLS").await?;
        let Conn::Plain(tcp) = std::mem::replace(&mut s.conn, Conn::Closed) else { anyhow::bail!("smtp: STARTTLS on a TLS connection") };
        s.conn = Conn::Tls(Box::new(tokio::time::timeout(opts.timeout, tls_connect(&opts.host, tcp)).await.map_err(|_| anyhow::anyhow!("smtp timeout"))??));
        s.buf.clear();
        ehlo = s.command("EHLO leyra.local").await?;
    }
    drop(ehlo);
    if let Some(user) = &opts.user {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{}", opts.pass));
        s.command(&format!("AUTH PLAIN {token}")).await?;
    }
    s.command(&format!("MAIL FROM:<{}>", extract_address(from))).await?;
    s.command(&format!("RCPT TO:<{}>", extract_address(&mail.to))).await?;
    s.command("DATA").await?;
    s.command(&format!("{}\r\n.", message(from, mail))).await?;
    // Like the Bun client, a failed QUIT after an accepted message is not an error.
    let _ = s.command("QUIT").await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// A scripted SMTP server: answers each command, records what it received.
    async fn fake_server(starttls: bool) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let (r, mut w) = sock.into_split();
            let mut r = BufReader::new(r);
            let mut seen = Vec::new();
            w.write_all(b"220 fake ESMTP\r\n").await.unwrap();
            let mut in_data = false;
            let mut line = String::new();
            loop {
                line.clear();
                if r.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let l = line.trim_end_matches("\r\n").to_string();
                seen.push(l.clone());
                if in_data {
                    if l == "." {
                        in_data = false;
                        w.write_all(b"250 queued\r\n").await.unwrap();
                    }
                    continue;
                }
                let reply: &[u8] = if l.starts_with("EHLO") {
                    if starttls { b"250-fake\r\n250-STARTTLS\r\n250 AUTH PLAIN\r\n" } else { b"250-fake\r\n250 AUTH PLAIN\r\n" }
                } else if l.starts_with("AUTH") {
                    b"235 ok\r\n"
                } else if l == "DATA" {
                    in_data = true;
                    b"354 go\r\n"
                } else if l.starts_with("RCPT TO:<bad@") {
                    b"550 no such user\r\n"
                } else if l == "QUIT" {
                    w.write_all(b"221 bye\r\n").await.unwrap();
                    break;
                } else {
                    b"250 ok\r\n"
                };
                w.write_all(reply).await.unwrap();
            }
            seen
        });
        (port, handle)
    }

    fn opts(port: u16, user: Option<&str>) -> SmtpOptions {
        SmtpOptions { host: "127.0.0.1".into(), port, secure: false, user: user.map(String::from), pass: "pw".into(), timeout: Duration::from_secs(5) }
    }

    #[tokio::test]
    async fn delivers_with_auth_and_dot_stuffing() {
        let (port, server) = fake_server(false).await;
        let mail = Mail { to: "Bob <bob@example.com>".into(), subject: "Hi\r\nBcc: x".into(), text: "line one\n.dot line\nend".into(), html: None };
        send_smtp(&opts(port, Some("me")), "Leyra <no-reply@leyra.local>", &mail).await.unwrap();
        let seen = server.await.unwrap();
        assert_eq!(seen[0], "EHLO leyra.local");
        assert_eq!(seen[1], format!("AUTH PLAIN {}", base64::engine::general_purpose::STANDARD.encode("\0me\0pw")));
        assert_eq!(seen[2], "MAIL FROM:<no-reply@leyra.local>");
        assert_eq!(seen[3], "RCPT TO:<bob@example.com>");
        assert!(seen.contains(&"Subject: Hi Bcc: x".to_string()));
        assert!(seen.contains(&"..dot line".to_string()));
        assert_eq!(seen.last().unwrap(), "QUIT");
    }

    #[tokio::test]
    async fn fails_on_error_replies() {
        let (port, _server) = fake_server(false).await;
        let mail = Mail { to: "bad@example.com".into(), subject: "s".into(), text: "t".into(), html: None };
        let err = send_smtp(&opts(port, None), "a@b.c", &mail).await.unwrap_err();
        assert!(err.to_string().contains("550"), "{err}");
    }

    #[tokio::test]
    async fn skips_starttls_without_credentials() {
        let (port, server) = fake_server(true).await;
        let mail = Mail { to: "c@d.e".into(), subject: "Grüße".into(), text: "t".into(), html: Some("<b>t</b>".into()) };
        send_smtp(&opts(port, None), "a@b.c", &mail).await.unwrap();
        let seen = server.await.unwrap();
        assert!(!seen.iter().any(|l| l == "STARTTLS"));
        assert!(seen.iter().any(|l| l.starts_with("Subject: =?UTF-8?B?")));
        assert!(seen.iter().any(|l| l.starts_with("Content-Type: multipart/alternative")));
    }
}
