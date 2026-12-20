use std::time::Duration;

use axum::body::Bytes;
use axum::http::StatusCode;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::session::{is_safe_hls_filename, SessionManager};

const MAX_INGEST_BYTES: usize = 128 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Spawns a dedicated, half-close-safe loopback HTTP/1.1 ingest server for `ffmpeg -method PUT`
/// / `POST` uploads into `HlsRingBuffer`.
///
/// Why this exists: `axum::serve` uses `hyper`'s default `half_close(false)`, which immediately
/// cancels the request handler future when a client (`ffmpeg 9.1`'s HLS muxer) sends a chunked
/// `PUT init.mp4` and closes its write half before reading the `200 OK` response — silently
/// dropping `init.mp4` and causing startup timeouts. This listener always reads the complete
/// upload through `0\r\n\r\n` / `Content-Length` and commits it atomically before responding.
pub async fn spawn_hls_ingest_server(
    sessions: SessionManager,
) -> Result<(String, tokio::task::JoinHandle<()>), std::io::Error> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let base_url = format!("http://127.0.0.1:{port}");
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let _ = stream.set_nodelay(true);
            let sess = sessions.clone();
            tokio::spawn(async move {
                let _ = handle_connection(stream, sess).await;
            });
        }
    });
    Ok((base_url, handle))
}

async fn handle_connection(stream: TcpStream, sessions: SessionManager) -> Result<(), ()> {
    let (rd, mut wr) = stream.into_split();
    let mut reader = BufReader::with_capacity(64 * 1024, rd);

    loop {
        let mut req_line = String::new();
        let n = match tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut req_line)).await {
            Ok(Ok(n)) => n,
            _ => return Ok(()),
        };
        if n == 0 {
            return Ok(());
        }
        let req_line = req_line.trim_end_matches(['\r', '\n']);
        if req_line.is_empty() {
            continue;
        }
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let path = target.split('?').next().unwrap_or(target);

        let mut content_length: Option<usize> = None;
        let mut is_chunked = false;
        let mut close_after = false;

        loop {
            let mut line = String::new();
            let hn = match tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut line)).await {
                Ok(Ok(n)) => n,
                _ => return Ok(()),
            };
            if hn == 0 {
                return Ok(());
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_ascii_lowercase();
                if key == "content-length" {
                    content_length = val.parse::<usize>().ok();
                } else if key == "transfer-encoding" && val.contains("chunked") {
                    is_chunked = true;
                } else if key == "connection" && val.contains("close") {
                    close_after = true;
                }
            }
        }

        if method != "PUT" && method != "POST" {
            let status = StatusCode::METHOD_NOT_ALLOWED;
            eprintln!("[internal-hls] NON-2XX {method} {path} -> {status}");
            let _ = write_response(&mut wr, status, true).await;
            return Ok(());
        }

        let parsed = parse_internal_hls_path(path);
        let body = if is_chunked {
            read_chunked_body(&mut reader, MAX_INGEST_BYTES).await
        } else if let Some(len) = content_length {
            read_fixed_body(&mut reader, len, MAX_INGEST_BYTES).await
        } else {
            Ok(Bytes::new())
        };

        let status = match (parsed, body) {
            (None, _) => StatusCode::NOT_FOUND,
            (_, Err(code)) => code,
            (Some((session_id, gen, token, file)), Ok(data)) => {
                if !is_safe_hls_filename(&file) {
                    StatusCode::BAD_REQUEST
                } else {
                    match sessions.get_ring_for_put(&session_id, gen, &token).await {
                        Err(err) => err.status,
                        Ok(ring) => {
                            // RAM-budget pacing: pauses only when the forward RAM budget
                            // (92% of ram_buffer_limit_mb / 600 segments) is full or macOS
                            // memory pressure is active.
                            if !ring.wait_for_backpressure(&file).await
                                || !ring.commit_file(&file, data).await
                            {
                                StatusCode::NOT_FOUND
                            } else {
                                StatusCode::OK
                            }
                        }
                    }
                }
            }
        };

        if !status.is_success() {
            eprintln!("[internal-hls] NON-2XX {method} {path} -> {status}");
        }
        // Ignore EPIPE / ECONNRESET when ffmpeg moves on immediately after sending `0\r\n\r\n`.
        if write_response(&mut wr, status, close_after).await.is_err() || close_after {
            return Ok(());
        }
    }
}

/// Parses `/internal/hls/{session_id}/g/{gen}/{token}/{file}`.
pub fn parse_internal_hls_path(path: &str) -> Option<(String, u64, String, String)> {
    let rest = path.strip_prefix("/internal/hls/")?;
    let mut segs = rest.split('/');
    let session_id = segs.next()?.to_string();
    if segs.next()? != "g" {
        return None;
    }
    let gen: u64 = segs.next()?.parse().ok()?;
    let token = segs.next()?.to_string();
    let file = segs.next()?.to_string();
    if segs.next().is_some() || session_id.is_empty() || token.is_empty() || file.is_empty() {
        return None;
    }
    Some((session_id, gen, token, file))
}

async fn read_fixed_body<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    len: usize,
    max_bytes: usize,
) -> Result<Bytes, StatusCode> {
    if len > max_bytes {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let mut buf = vec![0u8; len];
    tokio::time::timeout(READ_TIMEOUT, reader.read_exact(&mut buf))
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(Bytes::from(buf))
}

async fn read_chunked_body<R: AsyncBufReadExt + AsyncReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Bytes, StatusCode> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut size_line))
            .await
            .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        if n == 0 {
            return Err(StatusCode::BAD_REQUEST);
        }
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex, 16).map_err(|_| StatusCode::BAD_REQUEST)?;
        if chunk_len == 0 {
            // Drain trailing empty line / optional trailers.
            loop {
                let mut trailer = String::new();
                let tn = tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut trailer))
                    .await
                    .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
                    .map_err(|_| StatusCode::BAD_REQUEST)?;
                if tn == 0 || trailer.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
            }
            return Ok(Bytes::from(out));
        }
        if out.len().saturating_add(chunk_len) > max_bytes {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let start = out.len();
        out.resize(start + chunk_len, 0);
        tokio::time::timeout(READ_TIMEOUT, reader.read_exact(&mut out[start..]))
            .await
            .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        let mut crlf = [0u8; 2];
        tokio::time::timeout(READ_TIMEOUT, reader.read_exact(&mut crlf))
            .await
            .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
            .map_err(|_| StatusCode::BAD_REQUEST)?;
    }
}

async fn write_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: StatusCode,
    close: bool,
) -> std::io::Result<()> {
    let conn = if close { "close" } else { "keep-alive" };
    let reason = status.canonical_reason().unwrap_or("Status");
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Length: 0\r\nConnection: {conn}\r\n\r\n",
        status.as_u16()
    );
    writer.write_all(head.as_bytes()).await?;
    writer.flush().await
}
