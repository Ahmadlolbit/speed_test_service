use std::net::{IpAddr, SocketAddr};

use axum::http::HeaderMap;
use ipnet::IpNet;

pub const FORWARDED_FOR: &str = "x-forwarded-for";

pub fn find(peer: IpAddr, headers: &HeaderMap, trusted_proxies: &[IpNet]) -> IpAddr {
    let peer = peer.to_canonical();
    if !is_trusted(peer, trusted_proxies) {
        return peer;
    }
    let entries: Vec<String> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
        .collect();
    for entry in entries.iter().flat_map(|value| value.split(',')).rev() {
        match address_of(entry) {
            None => return peer,
            Some(address) if is_trusted(address, trusted_proxies) => {}
            Some(address) => return address,
        }
    }
    peer
}

fn address_of(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|socket| socket.ip()))
        .ok()
        .map(|address| address.to_canonical())
}

fn is_trusted(address: IpAddr, trusted_proxies: &[IpNet]) -> bool {
    trusted_proxies.iter().any(|net| net.contains(&address))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn nets(list: &[&str]) -> Vec<IpNet> {
        list.iter()
            .map(|net| {
                net.parse::<IpNet>()
                    .or_else(|_| net.parse::<IpAddr>().map(IpNet::from))
                    .unwrap()
            })
            .collect()
    }

    fn forwarded(lines: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(FORWARDED_FOR, HeaderValue::from_str(line).unwrap());
        }
        headers
    }

    #[test]
    fn without_proxies_the_peer_is_the_client() {
        assert_eq!(
            find(ip("203.0.113.77"), &HeaderMap::new(), &[]),
            ip("203.0.113.77")
        );
    }

    #[test]
    fn a_forwarded_address_from_an_untrusted_peer_is_ignored() {
        let headers = forwarded(&["203.0.113.50"]);
        assert_eq!(find(ip("203.0.113.77"), &headers, &[]), ip("203.0.113.77"));
        assert_eq!(
            find(ip("203.0.113.77"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.77")
        );
    }

    #[test]
    fn a_trusted_proxy_hands_on_the_address_it_saw() {
        let headers = forwarded(&["203.0.113.50"]);
        assert_eq!(
            find(ip("203.0.113.5"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
        assert_eq!(
            find(ip("203.0.113.5"), &headers, &nets(&["203.0.113.5"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn a_trusted_proxy_without_the_header_is_the_client() {
        assert_eq!(
            find(
                ip("203.0.113.5"),
                &HeaderMap::new(),
                &nets(&["203.0.113.0/28"])
            ),
            ip("203.0.113.5")
        );
    }

    #[test]
    fn a_chain_is_read_from_the_right_skipping_trusted_addresses() {
        let headers = forwarded(&["203.0.113.50, 203.0.113.99, 203.0.113.3, 203.0.113.2"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.99")
        );
    }

    #[test]
    fn a_forged_entry_left_of_the_real_client_is_not_taken() {
        let headers = forwarded(&["127.0.0.1, 203.0.113.66, 203.0.113.50"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn a_forged_trusted_address_from_the_client_does_not_hide_it() {
        let headers = forwarded(&["203.0.113.9, 203.0.113.50"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn only_trusted_addresses_leave_the_peer() {
        let headers = forwarded(&["203.0.113.3, 203.0.113.2"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.1")
        );
    }

    #[test]
    fn an_entry_may_carry_a_port() {
        let headers = forwarded(&["203.0.113.99, 203.0.113.50:1234, 203.0.113.2:443"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
        let headers = forwarded(&["203.0.113.99, [2001:db8::1]:1234"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("2001:db8::1")
        );
        let headers = forwarded(&["[::ffff:203.0.113.50]:1234"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn a_trusted_entry_with_a_port_is_skipped() {
        let headers = forwarded(&["203.0.113.50, [2001:db8:ffff::2]:80, 203.0.113.2:443"]);
        assert_eq!(
            find(
                ip("203.0.113.1"),
                &headers,
                &nets(&["203.0.113.0/28", "2001:db8:ffff::/48"])
            ),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn the_walk_stops_at_an_entry_that_is_not_an_address() {
        for garbage in [
            "unknown",
            "",
            " ",
            "[2001:db8::1]",
            "300.1.1.1",
            "203.0.113.50:99999",
            "203.0.113.50:",
            "2001:db8::1:1234:x",
            ";",
            "_hidden",
        ] {
            let line = format!("203.0.113.99, {garbage}, 203.0.113.2");
            let headers = forwarded(&[&line]);
            assert_eq!(
                find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
                ip("203.0.113.1"),
                "{line}"
            );
        }
    }

    #[test]
    fn an_address_left_of_a_broken_entry_is_never_taken() {
        let headers = forwarded(&["203.0.113.66, 203.0.113.50:1234"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
        let headers = forwarded(&["203.0.113.66, unknown"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.1")
        );
    }

    #[test]
    fn a_header_of_garbage_only_leaves_the_peer() {
        let headers = forwarded(&["unknown", "not an address,,"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.1")
        );
    }

    #[test]
    fn a_value_that_is_not_text_stops_the_walk() {
        let mut headers = forwarded(&["203.0.113.50"]);
        headers.append(
            FORWARDED_FOR,
            HeaderValue::from_bytes(b"\xff\xfe, 203.0.113.2").unwrap(),
        );
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.1")
        );
    }

    #[test]
    fn several_header_lines_are_one_list_in_their_order() {
        let headers = forwarded(&["203.0.113.50", "203.0.113.99, 203.0.113.3", "203.0.113.2"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.99")
        );
        let headers = forwarded(&["203.0.113.99", "203.0.113.50"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn ipv6_peers_proxies_and_clients() {
        let headers = forwarded(&["2001:db8:1::7, 2001:db8:ffff::2"]);
        assert_eq!(
            find(
                ip("2001:db8:ffff::1"),
                &headers,
                &nets(&["2001:db8:ffff::/48"])
            ),
            ip("2001:db8:1::7")
        );
        assert_eq!(
            find(
                ip("2001:db8:1::9"),
                &headers,
                &nets(&["2001:db8:ffff::/48"])
            ),
            ip("2001:db8:1::9")
        );
    }

    #[test]
    fn an_ipv4_peer_inside_ipv6_is_written_and_trusted_as_ipv4() {
        assert_eq!(
            find(ip("::ffff:203.0.113.77"), &HeaderMap::new(), &[]),
            ip("203.0.113.77")
        );
        let headers = forwarded(&["203.0.113.50"]);
        assert_eq!(
            find(
                ip("::ffff:203.0.113.1"),
                &headers,
                &nets(&["203.0.113.0/28"])
            ),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn an_ipv4_client_inside_ipv6_is_written_and_trusted_as_ipv4() {
        let headers = forwarded(&["::ffff:203.0.113.50"]);
        let client = find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"]));
        assert_eq!(client, ip("203.0.113.50"));
        assert_eq!(client.to_string(), "203.0.113.50");
        let headers = forwarded(&["203.0.113.50, ::ffff:203.0.113.2"]);
        assert_eq!(
            find(ip("203.0.113.1"), &headers, &nets(&["203.0.113.0/28"])),
            ip("203.0.113.50")
        );
    }

    #[test]
    fn mixed_families_in_one_chain() {
        let headers = forwarded(&["2001:db8:1::7, 203.0.113.2"]);
        assert_eq!(
            find(
                ip("2001:db8:ffff::1"),
                &headers,
                &nets(&["2001:db8:ffff::/48", "203.0.113.0/28"])
            ),
            ip("2001:db8:1::7")
        );
    }
}
