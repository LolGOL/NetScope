use super::*;
use std::num::NonZeroU32;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn summary() -> Request {
    Request::Analytics(Scope::Summary {
        window: Window::Day,
        country: Some("zz".to_owned().try_into().unwrap()),
    })
}

#[test]
fn contracts_preserve_missing_null_empty_zero_and_sufficiency() {
    let data = decode(&summary(), include_bytes!("../fixtures/summary.json")).unwrap();
    let analytics = data.analytics().unwrap();
    assert_eq!(analytics.totals.status, Field::Value(Health::Unknown));
    assert_eq!(analytics.totals.avg_upload_mbps, Field::Missing);
    assert_eq!(analytics.totals.avg_jitter_ms, Field::Null);
    assert_eq!(analytics.totals.avg_speed_ratio_pct, Field::Value(0.0));
    assert_eq!(analytics.server_outages, Field::Value(UnverifiedRows(0)));
    assert_eq!(analytics.hourly_heatmap, Field::Null);
    assert_eq!(analytics.daily_calendar, Field::Value(UnverifiedRows(1)));
    assert_eq!(analytics.updated_at, Field::Value(1_700_000_000));
    assert_eq!(analytics.totals.metrics.reporters, Field::Value(12));
    assert_eq!(
        analytics.totals.sufficiency(),
        Sufficiency::ReportedSufficient
    );
    assert_eq!(
        analytics.totals.metrics.success_rate,
        Field::Value(Rate::try_from(92.5).unwrap())
    );

    let asn = NonZeroU32::new(64512).unwrap();
    let region = Request::Analytics(Scope::Region {
        window: Window::Day,
        region: "zz-test".to_owned().try_into().unwrap(),
        asn: Some(asn),
        net_type: NetworkFilter::Mobile,
    });
    let Data::Region(region) = decode(&region, include_bytes!("../fixtures/region.json")).unwrap()
    else {
        panic!("expected region");
    };
    assert_eq!(region.asn, Field::Value(asn));
    assert_eq!(
        region.analytics.totals.sufficiency(),
        Sufficiency::Insufficient
    );
    assert_eq!(region.analytics.totals.effective_health(), None);
    assert!(matches!(region.analytics.timeline, Field::Value(rows) if rows.is_empty()));

    let isp = Request::Analytics(Scope::Isp {
        window: Window::Day,
        asn,
        country: Some("ZZ".to_owned().try_into().unwrap()),
        region: None,
    });
    let Data::Isp(isp) = decode(&isp, include_bytes!("../fixtures/isp.json")).unwrap() else {
        panic!("expected ISP");
    };
    assert_eq!(isp.region_code, Field::Null);
    assert_eq!(isp.isp.net_type_hint, Field::Value(NetworkType::Unknown));
    assert!(matches!(isp.analytics.timeline, Field::Null));
    assert_eq!(isp.analytics.totals.sufficiency(), Sufficiency::Unknown);

    let network = br#"{"status":true,"statusCode":200,"data":{"asn":64512,"network_token":"synthetic","net_type_hint":"other","is_datacenter":null}}"#;
    let Data::VisibleNetwork(network) = decode(&Request::Network, network).unwrap() else {
        panic!("expected network classification");
    };
    assert_eq!(network.asn, Field::Value(asn));
    assert_eq!(network.is_datacenter, Field::Null);
}

#[test]
fn rejects_contract_violations_and_uses_only_documented_parameters() {
    for data in [
        r#"{"window":"6h","totals":{}}"#,
        r#"{"window":"24h","country_code":"AA","totals":{}}"#,
        r#"{"window":"24h","country_code":null,"totals":{}}"#,
        r#"{"window":"24h","totals":null}"#,
        r#"{"window":"24h","totals":{"samples":-1}}"#,
        r#"{"window":"24h","totals":{"success_rate":101}}"#,
        r#"{"window":"24h","totals":{"insufficient_data":"false"}}"#,
    ] {
        let body = format!(r#"{{"status":true,"statusCode":200,"data":{data}}}"#);
        assert!(
            matches!(decode(&summary(), body.as_bytes()), Err(Error::Contract)),
            "{data}"
        );
    }
    assert!(matches!(decode(&summary(), b"{}"), Err(Error::Contract)));
    assert!(Country::try_from("ZZ?foo".to_owned()).is_err());
    assert!(RegionCode::try_from("zz/other".to_owned()).is_err());
    assert!(RegionCode::try_from("unknown".to_owned()).is_err());
    assert_eq!(
        url(&summary()).as_str(),
        "https://api.stealthsurf.net/public/radar/summary?window=24h&country=ZZ"
    );
    assert_eq!(
        url(&Request::Network).as_str(),
        "https://api.stealthsurf.net/public/radar/network"
    );
}

async fn response(wire: Vec<u8>) -> Response {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.unwrap());
        }
        let _ = stream.write_all(&wire).await;
    });
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!("http://{address}"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn http_classification_uses_status_and_retry_after() {
    for (status, headers, body, delay) in [
        (
            400,
            "",
            r#"{"message":"Bad Request","statusCode":400}"#,
            None,
        ),
        (302, "Location: https://example.invalid/\r\n", "", None),
        (
            429,
            "Retry-After: 1810\r\n",
            r#"{"status":false,"errorCode":429}"#,
            Some(1810),
        ),
        (503, "Retry-After: invalid\r\n", "", None),
    ] {
        let wire = format!(
            "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        );
        assert!(matches!(
            read(response(wire.into_bytes()).await, &summary()).await,
            Err(Error::Http {status: actual, retry_after}) if actual == status && retry_after == delay.map(Duration::from_secs)
        ));
    }
    let mut headers = header::HeaderMap::new();
    headers.insert(
        header::RETRY_AFTER,
        "Thu, 01 Jan 1970 00:01:05 GMT".parse().unwrap(),
    );
    assert_eq!(
        retry_after(&headers, SystemTime::UNIX_EPOCH),
        Some(Duration::from_secs(65))
    );
}

#[tokio::test]
async fn rejects_declared_and_chunked_oversize_and_unexpected_encoding() {
    for wire in [
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            NETWORK_LIMIT + 1
        ),
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            NETWORK_LIMIT + 1,
            "x".repeat(NETWORK_LIMIT + 1)
        ),
    ] {
        assert!(matches!(
            read(response(wire.into_bytes()).await, &Request::Network).await,
            Err(Error::BodyLimit)
        ));
    }
    let wire = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: 0\r\n\r\n";
    assert!(matches!(
        read(response(wire.to_vec()).await, &summary()).await,
        Err(Error::Contract)
    ));
}

#[test]
fn obeys_cache_control_age_and_expires() {
    let mut headers = header::HeaderMap::new();
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
    headers.insert(
        header::DATE,
        "Thu, 01 Jan 1970 00:00:00 GMT".parse().unwrap(),
    );
    headers.insert(
        header::EXPIRES,
        "Thu, 01 Jan 1970 00:02:00 GMT".parse().unwrap(),
    );
    headers.insert(header::AGE, "20".parse().unwrap());
    assert!(
        matches!(cache_policy(&headers, now), Policy::Reusable { fresh_for, allow_stale: true, allow_stale_capture: false }
        if fresh_for == Duration::from_secs(100))
    );
    headers.append(
        header::CACHE_CONTROL,
        r#"private, max-age="60", ext="x,no-store,y", must-revalidate"#
            .parse()
            .unwrap(),
    );
    assert!(
        matches!(cache_policy(&headers, now), Policy::Reusable { fresh_for, allow_stale: false, allow_stale_capture: false }
        if fresh_for == Duration::from_secs(40))
    );
    headers.append(header::CACHE_CONTROL, "NO-STORE".parse().unwrap());
    assert!(matches!(cache_policy(&headers, now), Policy::ViewOnly));
    headers.insert(header::CACHE_CONTROL, r#"no-cache="x""#.parse().unwrap());
    assert!(matches!(cache_policy(&headers, now), Policy::ViewOnly));
}
