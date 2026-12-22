use std::fmt;

use serde::{Deserialize, Serialize};

use crate::exec;
use crate::format;

#[derive(Serialize, Debug, PartialEq)]
pub struct Interface {
    pub name: String,
    pub state: String,
    pub mac: Option<String>,
    pub mtu: u32,
    pub addresses: Vec<Address>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Address {
    pub family: String,
    #[serde(rename(deserialize = "local"))]
    pub address: String,
    #[serde(rename(deserialize = "prefixlen"))]
    pub prefix_len: u8,
}

#[derive(Serialize, Debug, PartialEq, PartialOrd, Eq, Ord)]
pub struct Port {
    pub protocol: String,
    pub port: u16,
    pub address: String,
    pub process: Option<String>,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Interfaces(pub Vec<Interface>);

#[derive(Serialize)]
#[serde(transparent)]
pub struct Ports(pub Vec<Port>);

#[derive(Deserialize)]
struct IpLink {
    ifname: String,
    operstate: String,
    mtu: u32,
    address: Option<String>,
    #[serde(default)]
    addr_info: Vec<Address>,
}

pub fn interfaces() -> Result<Interfaces, String> {
    let text = exec::run("ip", &["-json", "address", "show"], "iproute2")?;
    parse_ip_json(&text).map(Interfaces)
}

pub fn ports() -> Result<Ports, String> {
    // -p only resolves processes the caller may inspect; others are listed without one.
    let text = exec::run("ss", &["-H", "-t", "-u", "-l", "-n", "-p"], "iproute2")?;
    parse_ss(&text).map(Ports)
}

fn parse_ip_json(text: &str) -> Result<Vec<Interface>, String> {
    let links: Vec<IpLink> =
        serde_json::from_str(text).map_err(|e| format!("unexpected 'ip -json' output: {e}"))?;
    Ok(links
        .into_iter()
        .map(|link| Interface {
            name: link.ifname,
            state: link.operstate.to_lowercase(),
            mac: link.address,
            mtu: link.mtu,
            addresses: link.addr_info,
        })
        .collect())
}

/// Parses `ss -H -tuln -p` lines:
/// `Netid State Recv-Q Send-Q Local:Port Peer:Port [users:(("name",pid=1,fd=3),...)]`.
/// Identical sockets (e.g. one process with many multicast sockets) are listed once.
fn parse_ss(text: &str) -> Result<Vec<Port>, String> {
    let mut ports = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 6 {
                return Err(format!("unexpected 'ss' line: {line}"));
            }
            let (protocol, local, users) = (fields[0], fields[4], &fields[6..]);
            let (address, port) = local
                .rsplit_once(':')
                .and_then(|(a, p)| Some((a, p.parse::<u16>().ok()?)))
                .ok_or_else(|| format!("unexpected local address in 'ss' line: {line}"))?;
            Ok(Port {
                protocol: protocol.to_string(),
                port,
                address: address.trim_start_matches('[').replace(']', ""),
                process: process_name(&users.join(" ")),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    ports.sort();
    ports.dedup();
    Ok(ports)
}

fn process_name(users: &str) -> Option<String> {
    let rest = users.strip_prefix("users:((\"")?;
    rest.split_once("\",").map(|(name, _)| name.to_string())
}

impl fmt::Display for Interfaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|i| {
                let addresses: Vec<String> = i
                    .addresses
                    .iter()
                    .map(|a| format!("{}/{}", a.address, a.prefix_len))
                    .collect();
                vec![
                    i.name.clone(),
                    i.state.clone(),
                    i.mac.clone().unwrap_or_else(|| "-".into()),
                    i.mtu.to_string(),
                    if addresses.is_empty() {
                        "-".into()
                    } else {
                        addresses.join(", ")
                    },
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["Interface", "State", "MAC", "MTU", "Addresses"],
            &rows,
        ))
    }
}

impl fmt::Display for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|p| {
                vec![
                    p.protocol.clone(),
                    p.port.to_string(),
                    p.address.clone(),
                    p.process.clone().unwrap_or_else(|| "-".into()),
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["Proto", "Port", "Address", "Process"],
            &rows,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ip_json() {
        let text = r#"[
            {"ifindex":1,"ifname":"lo","mtu":65536,"operstate":"UNKNOWN","address":"00:00:00:00:00:00",
             "addr_info":[{"family":"inet","local":"127.0.0.1","prefixlen":8,"scope":"host"}]},
            {"ifindex":2,"ifname":"wg0","mtu":1420,"operstate":"UNKNOWN"},
            {"ifindex":3,"ifname":"eth0","mtu":1500,"operstate":"UP","address":"52:54:00:12:34:56",
             "addr_info":[{"family":"inet","local":"10.0.0.5","prefixlen":24},
                          {"family":"inet6","local":"fe80::1","prefixlen":64}]}
        ]"#;
        let parsed = parse_ip_json(text).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].state, "unknown");
        assert_eq!(parsed[1].mac, None);
        assert!(parsed[1].addresses.is_empty());
        assert_eq!(
            parsed[2].addresses[1],
            Address {
                family: "inet6".into(),
                address: "fe80::1".into(),
                prefix_len: 64
            }
        );
    }

    #[test]
    fn rejects_invalid_ip_json() {
        assert!(parse_ip_json("not json").is_err());
    }

    #[test]
    fn parses_ss_lines() {
        let text = "\
tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=812,fd=3))
tcp LISTEN 0 128 [::]:22 [::]:*
udp UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:*
udp UNCONN 0 0 224.0.0.251:5353 0.0.0.0:* users:((\"avahi-daemon\",pid=5,fd=12))
udp UNCONN 0 0 224.0.0.251:5353 0.0.0.0:* users:((\"avahi-daemon\",pid=5,fd=12))
";
        let port = |protocol: &str, port, address: &str, process: Option<&str>| Port {
            protocol: protocol.into(),
            port,
            address: address.into(),
            process: process.map(Into::into),
        };
        assert_eq!(
            parse_ss(text).unwrap(),
            vec![
                port("tcp", 22, "0.0.0.0", Some("sshd")),
                port("tcp", 22, "::", None),
                port("udp", 53, "127.0.0.53%lo", None),
                port("udp", 5353, "224.0.0.251", Some("avahi-daemon")),
            ]
        );
    }

    #[test]
    fn parses_process_name_with_spaces() {
        assert_eq!(
            process_name("users:((\"my app\",pid=1,fd=3),(\"other\",pid=2,fd=4))").as_deref(),
            Some("my app")
        );
        assert_eq!(process_name(""), None);
    }

    #[test]
    fn rejects_malformed_ss_lines() {
        assert!(parse_ss("tcp LISTEN 0 128").is_err());
        assert!(parse_ss("tcp LISTEN 0 128 0.0.0.0:http 0.0.0.0:*").is_err());
    }
}
