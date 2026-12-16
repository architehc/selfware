use super::*;
use std::time::Duration;

// ---- is_private_or_internal_ip ----

#[test]
fn test_private_ip_v4() {
    assert!(is_private_or_internal_ip(&"127.0.0.1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"10.0.0.1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"192.168.1.1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"172.16.0.1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"169.254.0.1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"0.0.0.0".parse().unwrap()));
    assert!(!is_private_or_internal_ip(&"8.8.8.8".parse().unwrap()));
    assert!(!is_private_or_internal_ip(&"1.1.1.1".parse().unwrap()));
}

#[test]
fn test_private_ip_v6() {
    assert!(is_private_or_internal_ip(&"::1".parse().unwrap()));
    assert!(is_private_or_internal_ip(&"::".parse().unwrap()));
    assert!(!is_private_or_internal_ip(
        &"2606:4700::1111".parse().unwrap()
    ));
}

// ---- is_private_network_host ----

#[test]
fn test_private_network_host_localhost() {
    assert!(is_private_network_host("localhost"));
    assert!(is_private_network_host("foo.localhost"));
}

#[test]
fn test_private_network_host_ip() {
    assert!(is_private_network_host("127.0.0.1"));
    assert!(is_private_network_host("10.0.0.1"));
    assert!(!is_private_network_host("8.8.8.8"));
}

#[test]
fn test_private_network_host_ipv6_bracket() {
    assert!(is_private_network_host("[::1]"));
    assert!(!is_private_network_host("[2606:4700::1111]"));
}

#[test]
fn test_private_network_host_ipv6_bracket_invalid() {
    // Garbage inside brackets should not be treated as a valid host
    assert!(!is_private_network_host("[not-valid-ipv6]"));
    assert!(!is_private_network_host("[12345]"));
}

#[test]
fn socket_resolution_host_strips_url_ipv6_brackets() {
    let url = url::Url::parse("https://[2606:4700:4700::1111]/").unwrap();
    let serialized_host = url.host_str().unwrap();

    // WHATWG URL serialization retains IPv6 brackets, while Rust's
    // `(host, port)` socket resolvers require the bare literal.
    assert_eq!(serialized_host, "[2606:4700:4700::1111]");
    assert_eq!(
        host_for_socket_resolution(serialized_host),
        "2606:4700:4700::1111"
    );
}

#[test]
fn socket_resolution_host_leaves_dns_and_ipv4_hosts_unchanged() {
    assert_eq!(host_for_socket_resolution("example.com"), "example.com");
    assert_eq!(host_for_socket_resolution("192.0.2.1"), "192.0.2.1");
    assert_eq!(host_for_socket_resolution("[malformed"), "[malformed");
}

#[test]
fn test_private_network_host_random_hostname() {
    assert!(!is_private_network_host("example.com"));
}

// ---- validate_url_target ----

#[test]
fn test_validate_url_target_allows_localhost() {
    let url = url::Url::parse("http://localhost:8888/health").unwrap();
    let policy = validate_url_target(&url, false).unwrap();
    assert!(policy.allow_localhost);
    assert!(!policy.allow_private);
}

#[test]
fn test_validate_url_target_blocks_private_lan_without_opt_in() {
    let url = url::Url::parse("http://192.168.1.10:8000/health").unwrap();
    let error = validate_url_target(&url, false).unwrap_err();
    assert!(error
        .to_string()
        .contains("Blocked request to private/internal network address"));
}

#[test]
fn test_validate_url_target_allows_private_with_opt_in() {
    let url = url::Url::parse("http://192.168.1.10:8000/health").unwrap();
    let policy = validate_url_target(&url, true).unwrap();
    assert!(policy.allow_private);
}

#[test]
fn test_validate_url_target_rejects_non_http() {
    let url = url::Url::parse("ftp://example.com/file").unwrap();
    let err = validate_url_target(&url, false).unwrap_err();
    assert!(err.to_string().contains("Only HTTP and HTTPS"));
}

#[test]
fn test_validate_url_target_allows_public() {
    let url = url::Url::parse("https://example.com").unwrap();
    let policy = validate_url_target(&url, false).unwrap();
    assert!(!policy.allow_localhost);
    assert!(!policy.allow_private);
}

#[test]
fn localhost_permission_does_not_allow_private_dns_for_other_hosts() {
    assert!(!resolved_address_allowed(
        "redirect.example",
        "169.254.169.254".parse().unwrap(),
        false,
        true,
    ));
    assert!(!resolved_address_allowed(
        "redirect.example",
        "10.0.0.1".parse().unwrap(),
        false,
        true,
    ));
    assert!(resolved_address_allowed(
        "redirect.example",
        "1.1.1.1".parse().unwrap(),
        false,
        true,
    ));
}

#[test]
fn localhost_permission_is_limited_to_loopback_answers() {
    assert!(resolved_address_allowed(
        "localhost",
        "127.0.0.1".parse().unwrap(),
        false,
        true,
    ));
    assert!(!resolved_address_allowed(
        "localhost",
        "192.168.1.10".parse().unwrap(),
        false,
        true,
    ));
}

#[test]
fn public_request_cannot_redirect_to_localhost() {
    let initial =
        validate_url_target(&url::Url::parse("https://example.com").unwrap(), false).unwrap();
    let redirect = url::Url::parse("http://127.0.0.1/admin").unwrap();
    let error = validate_redirect_target(&redirect, &initial).unwrap_err();
    assert!(error.to_string().contains("public origin"));
}

#[test]
fn explicit_local_request_can_redirect_within_exact_authority() {
    let initial =
        validate_url_target(&url::Url::parse("http://localhost:8000").unwrap(), false).unwrap();
    let redirect = url::Url::parse("http://localhost:8000/next").unwrap();
    assert!(validate_redirect_target(&redirect, &initial).is_ok());
}

#[test]
fn explicit_local_request_cannot_redirect_to_alias_or_different_port() {
    let initial =
        validate_url_target(&url::Url::parse("http://localhost:8000").unwrap(), false).unwrap();
    for redirect in [
        "http://127.0.0.1:8000/next",
        "http://localhost:2375/next",
        "http://other.localhost:8000/next",
    ] {
        let error =
            validate_redirect_target(&url::Url::parse(redirect).unwrap(), &initial).unwrap_err();
        assert!(error.to_string().contains("initially authorized authority"));
    }
}

#[tokio::test]
async fn guarded_proxy_blocks_private_connect_without_explicit_local_target() {
    let upstream = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = upstream.local_addr().unwrap().port();
    let proxy = GuardedProxy::start(false, None).await.unwrap();
    let proxy_address = proxy.url().trim_start_matches("http://").to_string();
    let mut client = TcpStream::connect(proxy_address).await.unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut response = [0_u8; 64];
    let read = tokio::time::timeout(Duration::from_secs(1), client.read(&mut response)).await;
    assert!(
        !matches!(read, Ok(Ok(size)) if response[..size].starts_with(b"HTTP/1.1 200")),
        "private CONNECT must not establish a tunnel"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), upstream.accept())
            .await
            .is_err(),
        "blocked CONNECT must never reach the local service"
    );
}

#[tokio::test]
async fn guarded_proxy_allows_only_explicit_local_authority() {
    let upstream = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = upstream.local_addr().unwrap().port();
    let initial = url::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let proxy = GuardedProxy::start(false, Some(&initial)).await.unwrap();
    let proxy_address = proxy.url().trim_start_matches("http://").to_string();
    let mut client = TcpStream::connect(proxy_address).await.unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let (mut server, _) = tokio::time::timeout(Duration::from_secs(1), upstream.accept())
        .await
        .unwrap()
        .unwrap();
    let mut response = [0_u8; 64];
    let size = tokio::time::timeout(Duration::from_secs(1), client.read(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response[..size].starts_with(b"HTTP/1.1 200"));
    client.write_all(b"ping").await.unwrap();
    let mut ping = [0_u8; 4];
    server.read_exact(&mut ping).await.unwrap();
    assert_eq!(&ping, b"ping");
}

#[tokio::test]
async fn dropping_guarded_proxy_closes_active_tunnels() {
    let upstream = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = upstream.local_addr().unwrap().port();
    let initial = url::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let proxy = GuardedProxy::start(false, Some(&initial)).await.unwrap();
    let proxy_address = proxy.url().trim_start_matches("http://").to_string();
    let mut client = TcpStream::connect(proxy_address).await.unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let (mut server, _) = tokio::time::timeout(Duration::from_secs(1), upstream.accept())
        .await
        .unwrap()
        .unwrap();
    let mut response = [0_u8; 64];
    let size = client.read(&mut response).await.unwrap();
    assert!(response[..size].starts_with(b"HTTP/1.1 200"));

    drop(proxy);
    let mut byte = [0_u8; 1];
    let client_closed = tokio::time::timeout(Duration::from_secs(1), client.read(&mut byte))
        .await
        .expect("client side of tunnel remained open after proxy drop");
    assert!(matches!(client_closed, Ok(0) | Err(_)));
    let server_closed = tokio::time::timeout(Duration::from_secs(1), server.read(&mut byte))
        .await
        .expect("upstream side of tunnel remained open after proxy drop");
    assert!(matches!(server_closed, Ok(0) | Err(_)));
}

#[test]
fn test_net_policy_blocks_ipv6_link_local_site_local_and_zone_ids() {
    for host in [
        "[fe80::1]",
        "[fe80::a9fe:a9fe]",
        "[fe80::1%25en0]",
        "[fe80::1%en0]",
        "[fec0::1]",
        "[fec0::1%25eth0]",
    ] {
        assert!(
            is_private_network_host(host),
            "is_private_network_host must classify `{host}` as private/internal"
        );
        assert!(
            !is_trusted_local_network_host(host),
            "is_trusted_local_network_host must not trust `{host}`"
        );
    }
    assert!(!is_trusted_local_network_host("[::1%25lo0]"));
    assert!(is_trusted_local_network_host("[::1]"));

    for url_str in [
        "http://[fe80::1]/latest/meta-data/",
        "http://[fe80::a9fe:a9fe]/latest/meta-data/",
        "http://[fec0::1]/latest/meta-data/",
    ] {
        // `url::Url::parse` may itself reject a malformed IPv6 literal; in that
        // case the policy layer never sees a URL to validate, which is equally
        // a rejection. Only assert when parsing succeeds.
        if let Ok(parsed) = url::Url::parse(url_str) {
            assert!(
                validate_url_target(&parsed, false).is_err(),
                "validate_url_target must reject `{url_str}`"
            );
        }
    }

    // Zone-ID literals fail `url::Url::parse`, AND `parse_host_ip_with_zone` /
    // `is_private_network_host` still strip `%` / `%25` consistently if called directly.
    for zone_url in [
        "http://[fe80::1%25en0]/latest/meta-data/",
        "http://[2001:db8::1%25en0]/",
    ] {
        assert!(
            url::Url::parse(zone_url).is_err(),
            "url::Url::parse must reject zone-ID URL `{zone_url}`"
        );
    }
    assert_eq!(
        parse_host_ip_with_zone("[fe80::1%25en0]"),
        Some(("fe80::1".parse().unwrap(), true))
    );
    assert_eq!(
        parse_host_ip_with_zone("[2001:db8::1%25en0]"),
        Some(("2001:db8::1".parse().unwrap(), true))
    );
}

#[test]
fn test_net_policy_blocks_cloud_metadata_unconditionally_even_when_allow_private_is_true() {
    let initial_private = validate_url_target(
        &url::Url::parse("http://192.168.1.10:8080/start").unwrap(),
        true,
    )
    .expect("regular LAN IPv4 must still be allowed when allow_private is true");

    for metadata_url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.170.2/v2/credentials",
        "http://100.100.100.200/latest/meta-data/",
        "http://168.63.129.16/machine/",
        "http://[fd00:ec2::254]/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://[::ffff:169.254.170.2]/v2/credentials",
        "http://[::ffff:100.100.100.200]/latest/meta-data/",
        "http://[::ffff:168.63.129.16]/machine/",
        "http://[0:0:0:0:0:ffff:a9fe:a9fe]/latest/meta-data/",
        "http://[::ffff:0:169.254.169.254]/latest/meta-data/",
        "http://[64:ff9b::169.254.169.254]/latest/meta-data/",
        "http://[64:ff9b::100.100.100.200]/latest/meta-data/",
        "http://[2002:a9fe:a9fe::1]/latest/meta-data/",
        "http://[::169.254.169.254]/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://instance-data.ec2.internal/latest/meta-data/",
    ] {
        let parsed = url::Url::parse(metadata_url).unwrap();
        for allow_private in [false, true] {
            assert!(
                validate_url_target(&parsed, allow_private).is_err(),
                "validate_url_target(allow_private={allow_private}) must block `{metadata_url}`"
            );
        }
        assert!(
            validate_redirect_target(&parsed, &initial_private).is_err(),
            "validate_redirect_target with allow_private=true must block redirect to `{metadata_url}`"
        );
    }

    for meta_ip in [
        "169.254.169.254",
        "169.254.170.2",
        "100.100.100.200",
        "168.63.129.16",
        "fd00:ec2::254",
        "::ffff:169.254.169.254",
        "64:ff9b::169.254.169.254",
        "2002:a9fe:a9fe::1",
    ] {
        assert!(
            !resolved_address_allowed("rebind.example.com", meta_ip.parse().unwrap(), true, true),
            "resolved_address_allowed must reject DNS answer `{meta_ip}` even when allow_private=true"
        );
    }
}
