use std::{env, net::IpAddr};

use axum::http::HeaderMap;
use ipnet::IpNet;

// https://www.cloudflare.com/ips-v4 and https://www.cloudflare.com/ips-v6
const CLOUDFLARE_CIDRS: &str = include_str!("cloudflare-cidrs.txt");

pub fn cloudflare_ranges() -> Result<Vec<IpNet>, String> {
    let configured = match env::var("NODEYE_CLOUDFLARE_CIDRS") {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => String::new(),
        Err(error) => return Err(format!("Invalid NODEYE_CLOUDFLARE_CIDRS: {error}")),
    };
    let ranges = if configured.trim().is_empty() {
        CLOUDFLARE_CIDRS
    } else {
        &configured
    };
    ranges
        .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
        .filter(|range| !range.is_empty())
        .map(|range| {
            range
                .parse()
                .map_err(|_| format!("Invalid Cloudflare CIDR: {range}"))
        })
        .collect()
}

pub fn resolve(peer: IpAddr, headers: &HeaderMap, cloudflare: &[IpNet]) -> IpAddr {
    let peer = peer.to_canonical();
    if cloudflare.iter().any(|network| network.contains(&peer)) {
        let values = headers.get_all("cf-connecting-ip");
        let mut values = values.iter();
        if let Some(value) = values.next()
            && values.next().is_none()
            && let Ok(value) = value.to_str()
            && let Ok(address) = value.trim().parse::<IpAddr>()
        {
            return address.to_canonical();
        }
    }
    peer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusts_one_valid_header_from_cloudflare_peers_only() {
        let ranges: Vec<IpNet> = CLOUDFLARE_CIDRS
            .lines()
            .map(|range| range.parse().unwrap())
            .collect();
        let ipv4 = "104.16.0.9".parse().unwrap();
        let mapped = "::ffff:104.16.0.9".parse().unwrap();
        let ipv6 = "2606:4700::9".parse().unwrap();
        let direct = "127.0.0.1".parse().unwrap();
        let visitor: IpAddr = "2001:db8::1".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.2".parse().unwrap());
        headers.insert("x-real-ip", "203.0.113.3".parse().unwrap());
        headers.insert("true-client-ip", "203.0.113.4".parse().unwrap());
        assert_eq!(resolve(ipv4, &headers, &ranges), ipv4);
        headers.insert("cf-connecting-ip", "2001:db8::1".parse().unwrap());
        assert_eq!(resolve(direct, &headers, &ranges), direct);
        for peer in [ipv4, mapped, ipv6] {
            assert_eq!(resolve(peer, &headers, &ranges), visitor);
        }
        headers.append("cf-connecting-ip", "2001:db8::1".parse().unwrap());
        assert_eq!(resolve(ipv6, &headers, &ranges), ipv6);
        for invalid in ["2001:db8::1, 203.0.113.2", "203.0.113.2:42"] {
            headers.insert("cf-connecting-ip", invalid.parse().unwrap());
            assert_eq!(resolve(ipv4, &headers, &ranges), ipv4);
        }
    }
}
