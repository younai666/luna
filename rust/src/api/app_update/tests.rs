use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::thread;

const HELLO_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

#[test]
fn selects_newest_installable_release_including_beta() {
    let releases = serde_json::from_str(r#"[
      {"tag_name":"v2.0.0","draft":true,"body":null,"assets":[{"name":"Luna-2.0.0-x86_64.apk","size":100}]},
      {"tag_name":"v1.0.0","draft":false,"body":null,"assets":[{"name":"Luna-1.0.0-arm64-v8a.apk","size":100}]},
      {"tag_name":"v1.0.0-beta.2","draft":false,"body":null,"assets":[{"name":"Luna-1.0.0-beta.2-x86_64.apk","size":100}]},
      {"tag_name":"v1.0.0-beta.11","draft":false,"body":"New","assets":[{"name":"Luna-1.0.0-beta.11-x86_64.apk","size":101},{"name":"SHA256SUMS.txt","size":64}]}
    ]"#).unwrap();
    let release = select_release(
        releases,
        &Version::parse("1.0.0-beta.1").unwrap(),
        &["x86_64".into()],
    )
    .unwrap()
    .unwrap();
    assert_eq!(release.version, "1.0.0-beta.11");
    assert_eq!(release.digest, "SHA256SUMS.txt");
    assert!(Version::parse("1.0.0") > Version::parse("1.0.0-rc.7"));
    assert!(!allowed_name("1.0.0", "../Luna-1.0.0-x86_64.apk"));
}

#[test]
fn selects_first_compatible_abi_with_integrity_metadata() {
    let digest = format!("sha256:{HELLO_SHA256}");
    let assets = serde_json::json!([{
        "name": "Luna-1.0.0-x86_64.apk",
        "size": 5,
        "state": "starter",
        "digest": digest
    }, {
        "name": "Luna-1.0.0-arm64-v8a.apk",
        "size": 5,
        "state": "uploaded"
    }, {
        "name": "Luna-1.0.0-armeabi-v7a.apk",
        "size": 5,
        "state": "uploaded",
        "digest": digest
    }]);
    let payload = serde_json::json!([{
        "tag_name": "v1.0.0",
        "draft": false,
        "body": null,
        "assets": assets
    }]);
    let installed = Version::parse("1.0.0-beta.2").unwrap();
    let select = |abis: &[&str]| {
        let abis: Vec<String> = abis.iter().map(|value| (*value).to_owned()).collect();
        select_release(
            serde_json::from_value(payload.clone()).unwrap(),
            &installed,
            &abis,
        )
    };
    assert_eq!(select(&["x86_64", "arm64-v8a"]).err(), Some("artifact"));
    assert_eq!(select(&["unsupported"]).err(), Some("abi"));
    let fallback = select(&["x86_64", "arm64-v8a", "armeabi-v7a"])
        .unwrap()
        .unwrap();
    assert_eq!(fallback.apk_name, "Luna-1.0.0-armeabi-v7a.apk");
    assert_eq!(fallback.digest, HELLO_SHA256);
}

fn serve(
    listener: TcpListener,
    resource: &'static str,
    header: &'static str,
    responses: Vec<(Option<&'static str>, &'static str)>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for (expected_header, response) in responses {
            let (mut connection, _) = listener.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&connection);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, format!("GET {resource} HTTP/1.1\r\n"));
            let mut received_header = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case(header) {
                        received_header = Some(value.trim().to_owned());
                    }
            }
            assert_eq!(received_header.as_deref(), expected_header);
            connection.write_all(response.as_bytes()).unwrap();
        }
    })
}

#[test]
fn revalidates_cached_releases_with_etag_and_304() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/releases");
    let path = std::env::temp_dir().join(format!(
        "luna-update-etag-{}-{}.json",
        std::process::id(),
        addr.port()
    ));
    let server = serve(
        listener,
        "/releases",
        "If-None-Match",
        vec![
            (
                None,
                "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
            ),
            (
                None,
                concat!(
                    "HTTP/1.1 200 OK\r\nETag: W/\"empty\"\r\n",
                    "Content-Length: 2\r\nConnection: close\r\n\r\n[]"
                ),
            ),
            (
                Some("W/\"empty\""),
                "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
            ),
        ],
    );
    let http = client().unwrap();
    let now = 10_000;
    assert_eq!(
        refresh_releases(http, &url, &path, now - 1, MANUAL_FRESHNESS).err(),
        Some("metadata")
    );
    let revalidated_at = now + MANUAL_FRESHNESS;
    for check_at in [now, revalidated_at - 1, revalidated_at] {
        assert!(
            refresh_releases(http, &url, &path, check_at, MANUAL_FRESHNESS)
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(read_cache(&path).checked_at, revalidated_at);
    server.join().unwrap();
    assert!(
        refresh_releases(http, &url, &path, revalidated_at + 1, MANUAL_FRESHNESS)
            .unwrap()
            .is_empty()
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn rate_limit_suppresses_requests_until_reset() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/releases");
    let path = std::env::temp_dir().join(format!(
        "luna-update-cooldown-{}-{}.json",
        std::process::id(),
        addr.port()
    ));
    let server = serve(
        listener,
        "/releases",
        "If-None-Match",
        vec![
            (
                None,
                concat!(
                    "HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\n",
                    "X-RateLimit-Reset: 10240\r\nRetry-After: 120\r\n",
                    "Content-Length: 0\r\nConnection: close\r\n\r\n"
                ),
            ),
            (
                None,
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]",
            ),
        ],
    );
    let http = client().unwrap();
    for check_at in [10_000, 10_001, 10_239] {
        assert_eq!(
            refresh_releases(http, &url, &path, check_at, MANUAL_FRESHNESS).err(),
            Some("rate_limit")
        );
        assert_eq!(read_cache(&path).retry_at, 10_240);
    }
    assert!(refresh_releases(http, &url, &path, 10_240, MANUAL_FRESHNESS).is_ok());
    assert_eq!(read_cache(&path).retry_at, 0);
    server.join().unwrap();
    fs::remove_file(path).unwrap();
}

#[test]
fn resumes_a_partial_response_and_verifies_sha256() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/local-test.apk");
    let server = serve(
        listener,
        "/local-test.apk",
        "Range",
        vec![(
            Some("bytes=2-"),
            concat!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-4/5\r\n",
                "Content-Length: 3\r\nConnection: close\r\n\r\nllo",
            ),
        )],
    );
    let path = std::env::temp_dir().join(format!(
        "luna-update-range-{}-{}.part",
        std::process::id(),
        addr.port()
    ));
    fs::write(&path, b"he").unwrap();
    assert!(fill_and_verify(client().unwrap(), &url, &path, 2, 5, HELLO_SHA256).is_ok());
    server.join().unwrap();
    assert!(verify(&path, 5, HELLO_SHA256).unwrap());
    assert!(!verify(&path, 5, &"0".repeat(64)).unwrap());
    fs::remove_file(path).unwrap();
}

#[test]
fn interrupted_download_keeps_partial_and_restarts_a_rejected_range() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/local.apk");
    let server = serve(
        listener,
        "/local.apk",
        "Range",
        vec![
            (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhe"),
            (Some("bytes=2-"), "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nworld"),
            (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello"),
        ],
    );
    let ready = std::env::temp_dir().join(format!(
        "luna-range-restart-{}-{}.apk",
        std::process::id(),
        addr.port()
    ));
    let part = ready.with_extension("apk.part");
    let http = client().unwrap();
    let download = || download_verified(http, &url, &part, &ready, 5, HELLO_SHA256);
    assert!(matches!(download(), Err(LunaDownloadStatus::Network)));
    assert_eq!(fs::read(&part).unwrap(), b"he");
    assert!(!ready.exists());
    assert!(matches!(download(), Err(LunaDownloadStatus::Integrity)));
    assert!(!part.exists());
    assert!(!ready.exists());
    assert!(download().is_ok());
    assert_eq!(fs::read(&ready).unwrap(), b"hello");
    assert!(!part.exists());
    server.join().unwrap();
    fs::remove_file(ready).unwrap();
}

#[test]
fn refuses_asset_redirect_to_untrusted_url() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/redirect", listener.local_addr().unwrap());
    let server = serve(
        listener,
        "/redirect",
        "Range",
        vec![(
            None,
            concat!(
                "HTTP/1.1 302 Found\r\nLocation: https://untrusted.invalid/not-luna.apk\r\n",
                "Content-Length: 0\r\nConnection: close\r\n\r\n",
            ),
        )],
    );
    let http = client().unwrap();
    assert!(matches!(
        request_asset(http, &url, 0),
        Err(LunaDownloadStatus::Integrity)
    ));
    server.join().unwrap();
}

#[test]
fn rejects_untrusted_asset_entry_url_before_connecting() {
    let http = client().unwrap();
    for bad in [
        "https://untrusted.invalid/Luna-1.0.0-arm64-v8a.apk",
        "http://example.com/Luna-1.0.0-arm64-v8a.apk",
    ] {
        assert!(matches!(probe_asset_size(http, bad), Err(LunaDownloadStatus::Integrity)));
        assert!(matches!(request_asset(http, bad, 0), Err(LunaDownloadStatus::Integrity)));
    }
}

#[test]
fn web_fallback_discovers_release_when_api_is_rate_limited() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let api_url = format!("http://{addr}/api/releases");
    let repo_base = format!("http://{addr}/younai666/luna");
    let path = std::env::temp_dir().join(format!(
        "luna-update-fallback-{}-{}.json",
        std::process::id(),
        addr.port()
    ));
    let checksum_body = format!("{HELLO_SHA256}  Luna-1.0.1-beta.5-arm64-v8a.apk\n");
    let server = thread::spawn(move || {
        for _ in 0..5 {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&conn);
            let mut req_line = String::new();
            reader.read_line(&mut req_line).unwrap();
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            let resp = if req_line.starts_with("GET /api/releases ") {
                concat!(
                    "HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\n",
                    "X-RateLimit-Reset: 20000\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .to_owned()
            } else if req_line.starts_with("HEAD /younai666/luna/releases/latest ") {
                concat!(
                    "HTTP/1.1 302 Found\r\nLocation: /younai666/luna/releases/tag/v1.0.1-beta.5\r\n",
                    "Content-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .to_owned()
            } else if req_line.starts_with(
                "GET /younai666/luna/releases/download/v1.0.1-beta.5/SHA256SUMS.txt ",
            ) {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    checksum_body.len(),
                    checksum_body
                )
            } else if req_line.starts_with(
                "HEAD /younai666/luna/releases/download/v1.0.1-beta.5/Luna-1.0.1-beta.5-arm64-v8a.apk ",
            ) {
                "HTTP/1.1 200 OK\r\nContent-Length: 11275197\r\nConnection: close\r\n\r\n"
                    .to_owned()
            } else {
                panic!("unexpected request: {req_line}");
            };
            conn.write_all(resp.as_bytes()).unwrap();
        }
    });

    let http = client().unwrap();
    let found = check_with_fallback(
        http,
        &api_url,
        &repo_base,
        &path,
        &Version::parse("1.0.1-beta.4").unwrap(),
        &["arm64-v8a".into()],
        10_000,
        MANUAL_FRESHNESS,
    )
    .unwrap()
    .unwrap();
    assert_eq!(found.version, "1.0.1-beta.5");
    assert_eq!(found.apk_name, "Luna-1.0.1-beta.5-arm64-v8a.apk");
    assert_eq!(found.size, 11_275_197);
    assert_eq!(found.digest, HELLO_SHA256);

    // Already up-to-date device should see Ok(None) even when API is still cooling down.
    let up_to_date = check_with_fallback(
        http,
        &api_url,
        &repo_base,
        &path,
        &Version::parse("1.0.1-beta.5").unwrap(),
        &["arm64-v8a".into()],
        11_000,
        MANUAL_FRESHNESS,
    )
    .unwrap();
    assert!(up_to_date.is_none());

    server.join().unwrap();
    fs::remove_file(path).unwrap();
}

#[test]
fn web_fallback_rejects_untrusted_redirect_host() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let repo_base = format!("http://{addr}/younai666/luna");
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&conn);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
            line.clear();
        }
        conn.write_all(
            concat!(
                "HTTP/1.1 302 Found\r\nLocation: https://evil.invalid/younai666/luna/releases/tag/v9.9.9\r\n",
                "Content-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    });
    assert_eq!(
        discover_latest_via_web(
            client().unwrap(),
            &repo_base,
            &Version::parse("1.0.1-beta.4").unwrap(),
            &["arm64-v8a".into()],
        )
        .err(),
        Some("metadata")
    );
    server.join().unwrap();
}
