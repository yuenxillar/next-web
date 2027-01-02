//! Minimal HTTP/1.1 client for TSA / OCSP / CRL requests (plain HTTP or HTTPS
//! via rustls with the webpki root store). Blocking, no external runtime.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use crate::{PdfResult, error::pdf_error::PdfError};

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> PdfResult<ParsedUrl> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| PdfError::SignatureError(format!("invalid URL: {url}")))?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => {
            return Err(PdfError::SignatureError(format!(
                "unsupported URL scheme: {scheme}"
            )));
        }
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => {
            let port = port.parse::<u16>().map_err(|_| {
                PdfError::SignatureError(format!("invalid port in URL: {url}"))
            })?;
            (host.to_string(), port)
        }
        _ => (
            authority.to_string(),
            if https { 443 } else { 80 },
        ),
    };
    if host.is_empty() {
        return Err(PdfError::SignatureError(format!("missing host in URL: {url}")));
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn open_stream(url: &ParsedUrl, timeout: Duration) -> PdfResult<Box<dyn ReadWrite>> {
    let address = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(|error| PdfError::SignatureError(format!("cannot resolve {}: {error}", url.host)))?
        .next()
        .ok_or_else(|| PdfError::SignatureError(format!("cannot resolve {}", url.host)))?;
    let stream = TcpStream::connect_timeout(&address, timeout).map_err(|error| {
        PdfError::SignatureError(format!("cannot connect to {}:{}: {error}", url.host, url.port))
    })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    if !url.https {
        return Ok(Box::new(stream));
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| PdfError::SignatureError(format!("TLS setup failed: {error}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(url.host.clone())
        .map_err(|error| PdfError::SignatureError(format!("invalid TLS host name: {error}")))?;
    let connection = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|error| PdfError::SignatureError(format!("TLS handshake failed: {error}")))?;
    Ok(Box::new(rustls::StreamOwned::new(connection, stream)))
}

pub(crate) fn http_request(
    method: &str,
    url: &str,
    content_type: Option<&str>,
    body: &[u8],
    timeout_secs: u64,
) -> PdfResult<(u16, Vec<u8>)> {
    let parsed = parse_url(url)?;
    let timeout = Duration::from_secs(timeout_secs.max(1));
    let mut stream = open_stream(&parsed, timeout)?;
    let mut header = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: next-web-document-pdf\r\nAccept: */*\r\nConnection: close\r\n",
        parsed.path,
        if (parsed.https && parsed.port == 443) || (!parsed.https && parsed.port == 80) {
            parsed.host.clone()
        } else {
            format!("{}:{}", parsed.host, parsed.port)
        }
    );
    if let Some(content_type) = content_type {
        header.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    if !body.is_empty() || method == "POST" {
        header.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    header.push_str("\r\n");
    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|error| PdfError::SignatureError(format!("HTTP write failed: {error}")))?;

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| PdfError::SignatureError(format!("HTTP read failed: {error}")))?;
    parse_http_response(&response)
}

fn parse_http_response(raw: &[u8]) -> PdfResult<(u16, Vec<u8>)> {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| PdfError::SignatureError("invalid HTTP response (no headers)".to_string()))?;
    let header = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| PdfError::SignatureError("empty HTTP response".to_string()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if name == "content-length" {
                content_length = value.parse::<usize>().ok();
            }
        }
    }
    let mut body = &raw[header_end + 4..];
    if chunked {
        return Ok((status, decode_chunked(body)?));
    }
    if let Some(length) = content_length {
        if body.len() > length {
            body = &body[..length];
        }
    }
    Ok((status, body.to_vec()))
}

fn decode_chunked(mut body: &[u8]) -> PdfResult<Vec<u8>> {
    let mut output = Vec::new();
    loop {
        let Some(line_end) = body.windows(2).position(|window| window == b"\r\n") else {
            break;
        };
        let line = String::from_utf8_lossy(&body[..line_end]);
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).unwrap_or(0);
        body = &body[line_end + 2..];
        if size == 0 {
            break;
        }
        if body.len() < size {
            output.extend_from_slice(body);
            break;
        }
        output.extend_from_slice(&body[..size]);
        body = &body[size..];
        if body.starts_with(b"\r\n") {
            body = &body[2..];
        }
    }
    Ok(output)
}

pub(crate) fn http_post(
    url: &str,
    content_type: &str,
    body: &[u8],
    timeout_secs: u64,
) -> PdfResult<Vec<u8>> {
    let (status, response) = http_request("POST", url, Some(content_type), body, timeout_secs)?;
    if status < 200 || status >= 300 {
        return Err(PdfError::SignatureError(format!(
            "HTTP request to {url} failed with status {status}"
        )));
    }
    Ok(response)
}

pub(crate) fn http_get(url: &str, timeout_secs: u64) -> PdfResult<Vec<u8>> {
    let (status, response) = http_request("GET", url, None, &[], timeout_secs)?;
    if status < 200 || status >= 300 {
        return Err(PdfError::SignatureError(format!(
            "HTTP request to {url} failed with status {status}"
        )));
    }
    Ok(response)
}
