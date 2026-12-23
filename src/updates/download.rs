//! Only GitHub and its release CDNs. Never log a signed redirect URL.
use super::*;
use anyhow::{Context, Result, bail, ensure};
use std::time::{Duration, Instant};

#[cfg(not(test))]
use crate::background::log;

// The opt-in live unit test has no app profile. Do not mix its requests
// into the user's runtime log. Full application tests use isolated profiles.
#[cfg(test)]
fn log(message: &str) {
    eprintln!("{message}");
}

const RETRIES: usize = 3;
const BUDGET: Duration = Duration::from_secs(15 * 60);

pub struct Progress {
    pub text: String,
    pub fraction: Option<f32>,
}

impl Progress {
    pub fn message(text: impl Into<String>) -> Self {
        let text = text.into();
        log(&format!("更新 · {text}"));
        Self {
            text,
            fraction: None,
        }
    }
}

fn size(bytes: usize) -> String {
    if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{:.2} MiB", bytes as f64 / 1048576.)
    }
}

fn progress(done: usize, total: Option<usize>, speed: usize) -> Progress {
    let fraction = total
        .filter(|&n| n > 0)
        .map(|n| (done as f32 / n as f32).min(1.));
    let amount = match (fraction, total) {
        (Some(f), Some(n)) => format!("{}% · {} / {}", (f * 100.) as u32, size(done), size(n)),
        _ => size(done),
    };
    Progress {
        text: format!("正在下载 · {amount} · {}/s", size(speed)),
        fraction,
    }
}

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

#[derive(Debug)]
enum Failure {
    Windows(&'static str, u32),
    Http(u32),
    Incomplete,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Windows(stage, code) => {
                let message = match *code {
                    ERROR_WINHTTP_TIMEOUT => "网络超时",
                    ERROR_WINHTTP_NAME_NOT_RESOLVED => "域名解析失败",
                    ERROR_WINHTTP_SECURE_FAILURE => "安全连接失败",
                    ERROR_WINHTTP_CONNECTION_ERROR => "连接中断",
                    _ => "网络请求失败",
                };
                write!(f, "{message}（{stage}，WinHTTP {code}）")
            }
            Self::Http(code) => write!(f, "服务器返回 HTTP {code}"),
            Self::Incomplete => f.write_str("文件接收不完整"),
        }
    }
}
impl std::error::Error for Failure {}
impl Failure {
    fn last(stage: &'static str) -> Self {
        Self::Windows(stage, unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        })
    }
    fn retry(&self) -> bool {
        matches!(
            self,
            Self::Windows(
                _,
                ERROR_WINHTTP_TIMEOUT
                    | ERROR_WINHTTP_NAME_NOT_RESOLVED
                    | ERROR_WINHTTP_CANNOT_CONNECT
                    | ERROR_WINHTTP_CONNECTION_ERROR
                    | ERROR_WINHTTP_RESEND_REQUEST
            ) | Self::Http(408 | 429 | 500 | 502 | 503 | 504)
                | Self::Incomplete
        )
    }
}

fn check(ok: i32, stage: &'static str) -> Result<()> {
    if ok == 0 {
        return Err(Failure::last(stage).into());
    }
    Ok(())
}

fn header(request: &Handle, field: u32) -> Result<Option<String>> {
    let mut buf = [0u16; 8192];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: the synchronous request and the buffer live through the call.
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            field,
            null(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
            null_mut(),
        )
    } == 0
    {
        let error = Failure::last("读取响应头");
        if matches!(error, Failure::Windows(_, ERROR_WINHTTP_HEADER_NOT_FOUND)) {
            return Ok(None);
        }
        return Err(error.into());
    }
    Ok(Some(String::from_utf16(&buf[..bytes as usize / 2])?))
}

#[derive(Default)]
struct Body {
    data: Vec<u8>,
    total: Option<usize>,
}
impl Body {
    fn response(
        &mut self,
        status: u32,
        length: Option<usize>,
        range: Option<&str>,
        limit: usize,
    ) -> Result<()> {
        let offset = self.data.len();
        match status {
            200 => {
                self.data.clear();
                self.total = length;
            }
            206 if offset > 0 => {
                let parsed = range
                    .and_then(|r| r.strip_prefix("bytes "))
                    .and_then(|r| r.split_once('/'))
                    .and_then(|(part, n)| {
                        let (start, end) = part.split_once('-')?;
                        Some((
                            start.parse::<usize>().ok()?,
                            end.parse::<usize>().ok()?,
                            n.parse::<usize>().ok()?,
                        ))
                    });
                let (start, end, n) = parsed.context("续传范围格式无效")?;
                ensure!(
                    start == offset
                        && end >= offset
                        && end.checked_add(1) == Some(n)
                        && self.total.is_none_or(|old| old == n)
                        && length.is_none_or(|len| len == n - offset),
                    "续传范围不匹配"
                );
                self.total = Some(n);
            }
            _ => return Err(Failure::Http(status).into()),
        }
        ensure!(self.total.is_none_or(|n| n <= limit), "文件超过大小限制");
        Ok(())
    }
}

// Retain partial bytes only within this confirmed operation. A new attempt
// always starts at GitHub to obtain a fresh signed URL.
pub(super) fn get(
    version: &str,
    name: &str,
    limit: usize,
    notify: &impl Fn(Progress),
) -> Result<Vec<u8>> {
    let origin = format!("/KripLex/LumenArc/releases/download/v{version}/{name}");
    let start = Instant::now();
    let mut body = Body::default();
    let manifest = name == "SHA256SUMS.txt";
    let label = if manifest {
        "校验清单"
    } else {
        "更新包"
    };
    for attempt in 0..=RETRIES {
        let offset = body.data.len();
        let result = request(&origin, &mut body, limit, start, notify);
        let elapsed = start.elapsed();
        let details = format!(
            "更新 v{version} {name} 第{}次 起点={offset} 已收={} 总量={} 耗时={}ms",
            attempt + 1,
            body.data.len(),
            body.total
                .map_or_else(|| "未知".to_owned(), |n| n.to_string()),
            elapsed.as_millis()
        );
        match result {
            Ok(()) => {
                log(&format!("{details} 下载成功"));
                return Ok(body.data);
            }
            Err(error) => {
                log(&format!("{details} 失败 {error:#}"));
                let failure = error.downcast_ref::<Failure>();
                let reset = offset > 0 && matches!(failure, Some(Failure::Http(416)));
                let delay = Duration::from_secs(1 << attempt);
                if attempt == RETRIES
                    || elapsed + delay >= BUDGET
                    || !(reset || failure.is_some_and(Failure::retry))
                {
                    bail!("{label}下载失败 · {error}")
                }
                if reset || manifest || body.total == Some(body.data.len()) {
                    body = Body::default()
                }
                notify(Progress::message(format!(
                    "{label} · {error}，{} 秒后重试（{}/{RETRIES}）",
                    delay.as_secs(),
                    attempt + 1
                )));
                std::thread::sleep(delay);
            }
        }
    }
    unreachable!()
}

fn request(
    origin: &str,
    body: &mut Body,
    limit: usize,
    start: Instant,
    notify: &impl Fn(Progress),
) -> Result<()> {
    #[cfg(debug_assertions)]
    if super::online_test()
        && origin.ends_with(".exe")
        && crate::dir().join("test-download-timeout").exists()
    {
        return Err(Failure::Windows("模拟超时", ERROR_WINHTTP_TIMEOUT).into());
    }
    let mut dest = None::<String>;
    let offset = body.data.len();
    let range = if offset > 0 {
        crate::wide(&format!("Range: bytes={offset}-\r\n"))
    } else {
        Vec::new()
    };
    // SAFETY: handles own synchronous requests, all UTF-16 and byte buffers
    // remain alive for the duration of each WinHTTP call.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("LumenArc"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))
        .ok_or_else(|| Failure::last("初始化"))?;
        check(
            WinHttpSetTimeouts(session.0, 5000, 8000, 8000, 60000),
            "设置超时",
        )?;
        for _ in 0..3 {
            ensure!(start.elapsed() < BUDGET, "下载总时长超限");
            let (server, path) = match &dest {
                None => ("github.com", origin),
                Some(url) => redirect(url).context("拒绝非 GitHub 下载地址")?,
            };
            let server_wide = crate::wide(server);
            let path_wide = crate::wide(path);
            let conn = Handle::new(WinHttpConnect(session.0, server_wide.as_ptr(), 443, 0))
                .ok_or_else(|| Failure::last("连接"))?;
            let request = Handle::new(WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                path_wide.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))
            .ok_or_else(|| Failure::last("创建请求"))?;
            let flags = WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION;
            let h = request.0;
            check(
                WinHttpSetOption(
                    h,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&raw const flags).cast(),
                    4,
                ),
                "请求选项",
            )?;
            let (headers, len) = if range.is_empty() {
                (null(), 0)
            } else {
                (range.as_ptr(), (range.len() - 1) as u32)
            };
            check(WinHttpSendRequest(h, headers, len, null(), 0, 0, 0), "发送")?;
            check(WinHttpReceiveResponse(h, null_mut()), "接收响应")?;
            let mut status = 0u32;
            let mut bytes = 4;
            check(
                WinHttpQueryHeaders(
                    h,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&raw mut status).cast(),
                    &mut bytes,
                    null_mut(),
                ),
                "读取状态",
            )?;
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                dest = Some(header(&request, WINHTTP_QUERY_LOCATION)?.context("缺少重定向地址")?);
                continue;
            }
            log(&format!(
                "更新响应 {server} HTTP {status} 请求起点={offset}"
            ));
            let length = header(&request, WINHTTP_QUERY_CONTENT_LENGTH)?
                .map(|s| s.parse::<usize>())
                .transpose()
                .context("文件长度无效")?;
            let content_range = header(&request, WINHTTP_QUERY_CONTENT_RANGE)?;
            body.response(status, length, content_range.as_deref(), limit)?;
            let mut buf = [0u8; 32768];
            let mut tick = Instant::now();
            let mut previous = body.data.len();
            let report = origin.ends_with(".exe");
            if report {
                notify(progress(previous, body.total, 0));
            }
            #[cfg(debug_assertions)]
            let interrupt = report
                && offset == 0
                && super::online_test()
                && crate::dir().join("test-interrupt-download").is_file();
            loop {
                ensure!(start.elapsed() < BUDGET, "下载总时长超限");
                let mut n = 0;
                check(
                    WinHttpReadData(h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n),
                    "接收数据",
                )?;
                let done = body.data.len() + n as usize;
                ensure!(
                    done <= body.total.unwrap_or(limit),
                    "接收数据超过声明长度或大小限制"
                );
                if n == 0 && (done == 0 || body.total.is_some_and(|total| total != done)) {
                    return Err(Failure::Incomplete.into());
                }
                body.data.extend_from_slice(&buf[..n as usize]);
                let elapsed = tick.elapsed();
                #[cfg(debug_assertions)]
                if interrupt && done >= 512 * 1024 {
                    notify(progress(
                        done,
                        body.total,
                        (done as f64 / elapsed.as_secs_f64().max(0.001)) as usize,
                    ));
                    log("测试：已接收部分更新包");
                    std::thread::sleep(Duration::from_millis(1300));
                    return Err(Failure::Windows("模拟中断", ERROR_WINHTTP_CONNECTION_ERROR).into());
                }
                if report && (elapsed >= Duration::from_millis(200) || n == 0) {
                    let speed =
                        ((done - previous) as f64 / elapsed.as_secs_f64().max(0.001)) as usize;
                    notify(progress(done, body.total, speed));
                    tick = Instant::now();
                    previous = done;
                }
                if n == 0 {
                    return Ok(());
                }
            }
        }
    }
    bail!("重定向次数超限")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn range_requires_a_contiguous_tail_and_a_consistent_total() {
        let mut body = Body {
            data: vec![1, 2],
            total: Some(5),
        };
        for range in [
            "bytes 1-4/5",
            "bytes 2-3/5",
            "bytes 2-5/6",
            "bytes 2-4/*",
            "bytes 2-18446744073709551615/5",
        ] {
            assert!(body.response(206, Some(3), Some(range), 8).is_err());
        }
        assert!(body.response(206, Some(2), Some("bytes 2-4/5"), 8).is_err());
        body.response(206, Some(3), Some("bytes 2-4/5"), 8).unwrap();
        assert_eq!(body.data, [1, 2]);
        body.response(200, Some(5), None, 8).unwrap();
        assert!(body.data.is_empty());
        assert!(body.response(206, None, Some("bytes 0-4/5"), 8).is_err());
        assert!(body.response(200, Some(9), None, 8).is_err());
    }
    #[test]
    fn progress_includes_size_percent_and_rate() {
        let p = progress(524288, Some(2097152), 1048576);
        assert_eq!(p.text, "正在下载 · 25% · 512.0 KiB / 2.00 MiB · 1.00 MiB/s");
        assert_eq!(progress(0, Some(0), 0).fraction, None);
    }
    #[test]
    fn retry_only_transient_errors() {
        assert!(Failure::Windows("读", ERROR_WINHTTP_TIMEOUT).retry());
        assert!(!Failure::Windows("证书", ERROR_WINHTTP_SECURE_FAILURE).retry());
        for code in [408, 429, 500, 502, 503, 504] {
            assert!(Failure::Http(code).retry())
        }
        for code in [401, 403, 404, 416] {
            assert!(!Failure::Http(code).retry())
        }
        assert_eq!(progress(4, None, 0).fraction, None);
        assert_eq!(progress(4, Some(8), 1).fraction, Some(0.5));
    }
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
        let b = get(&tag, "SHA256SUMS.txt", 65536, &|_| {}).unwrap();
        super::super::install::checksum(&b, "LumenArc.exe").unwrap();
    }
}
