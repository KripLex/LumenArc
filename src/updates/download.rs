//! The only accepted redirect is GitHub's release asset CDN. No automatic
//! redirects, cookies or credentials. Bound both body size and transfer time.
use super::*;
use anyhow::{Context, Result, ensure};
use std::time::{Duration, Instant};

fn redirect(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    (matches!(
        host,
        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
    ) && !path.contains(['\\', '#'])
        && path.bytes().all(|b| b.is_ascii_graphic()))
    .then_some((host, path))
}

pub(super) fn get(version: &str, name: &str, limit: usize) -> Result<Vec<u8>> {
    let origin = format!("/KripLex/LumenArc/releases/download/v{version}/{name}");
    let start = Instant::now();
    let mut dest = None::<String>;
    // SAFETY: WinHTTP uses synchronous handles. Request strings and buffers
    // live through each call; Handle closes successful opens on every path.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("LumenArc"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))
        .context("session")?;
        ensure!(WinHttpSetTimeouts(session.0, 5000, 8000, 8000, 15000) != 0);
        for _ in 0..3 {
            let (server, path) = match &dest {
                None => ("github.com", origin.as_str()),
                Some(url) => redirect(url).context("redirect")?,
            };
            let conn = Handle::new(WinHttpConnect(
                session.0,
                crate::wide(server).as_ptr(),
                443,
                0,
            ))
            .context("connect")?;
            let request = Handle::new(WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                crate::wide(path).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))
            .context("request")?;
            let flags = WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION;
            let h = request.0;
            ensure!(
                WinHttpSetOption(
                    h,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&raw const flags).cast(),
                    4
                ) != 0
                    && WinHttpSendRequest(h, null(), 0, null(), 0, 0, 0) != 0
                    && WinHttpReceiveResponse(h, null_mut()) != 0
            );
            let mut status = 0u32;
            let mut size = 4;
            ensure!(
                WinHttpQueryHeaders(
                    h,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&raw mut status).cast(),
                    &mut size,
                    null_mut()
                ) != 0
            );
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let mut buf = [0u16; 8192];
                size = size_of_val(&buf) as u32;
                ensure!(
                    WinHttpQueryHeaders(
                        h,
                        WINHTTP_QUERY_LOCATION,
                        null(),
                        buf.as_mut_ptr().cast(),
                        &mut size,
                        null_mut()
                    ) != 0
                );
                dest = Some(String::from_utf16(
                    &buf[..buf.iter().position(|&c| c == 0).context("location")?],
                )?);
                continue;
            }
            ensure!(status == 200, "HTTP {status}");
            let mut out = Vec::new();
            let mut buf = [0u8; 32768];
            loop {
                ensure!(start.elapsed() < Duration::from_secs(180));
                let mut n = 0;
                ensure!(WinHttpReadData(h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) != 0);
                if n == 0 {
                    ensure!(!out.is_empty());
                    return Ok(out);
                }
                ensure!(out.len() + n as usize <= limit);
                out.extend_from_slice(&buf[..n as usize]);
            }
        }
    }
    anyhow::bail!("redirect limit")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cdn_only() {
        assert!(redirect("https://release-assets.githubusercontent.com/a?b=c").is_some());
        for s in [
            "http://objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com.evil/a",
            "https://objects.githubusercontent.com@evil/a",
            "https://example.org/a",
            "https://objects.githubusercontent.com/a\\b",
        ] {
            assert!(redirect(s).is_none())
        }
    }
    #[test]
    #[ignore = "downloads the public checksum list only"]
    fn release_checksums() {
        let tag = fetch().unwrap();
        let b = get(&tag, "SHA256SUMS.txt", 65536).unwrap();
        super::super::install::checksum(&b, "LumenArc.exe").unwrap();
    }
}
