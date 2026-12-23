//! Linux exposes socket ownership through fd links and endpoints by inode.
use super::Owner;
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, BufReader},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

type Owners<'a> = FxHashMap<u64, (u32, Owner<'a>)>;

pub(super) fn process_name(pid: u32) -> String {
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| format!("PID {pid}"))
}

/// Walk only the requested trees. A thread other than the main one can fork
/// the network worker, so consult every task's children.
pub(super) fn socket_owners(roots: Vec<(u32, Owner<'_>)>) -> io::Result<Owners<'_>> {
    let mut pending = VecDeque::from(roots);
    let mut seen = FxHashSet::default();
    let mut owners = Owners::default();
    let mut readable = false;
    let mut denied = false;
    while let Some((pid, owner)) = pending.pop_front() {
        if pid == 0 || !seen.insert(pid) {
            continue;
        }
        let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
        if let Ok(tasks) = fs::read_dir(proc.join("task")) {
            for task in tasks.flatten() {
                if let Ok(children) = fs::read_to_string(task.path().join("children")) {
                    pending.extend(
                        children
                            .split_ascii_whitespace()
                            .filter_map(|s| s.parse::<u32>().ok())
                            .map(|child| (child, owner)),
                    );
                }
            }
        }
        let fds = match fs::read_dir(proc.join("fd")) {
            Ok(fds) => fds,
            Err(e) => {
                denied |= e.kind() == io::ErrorKind::PermissionDenied;
                continue;
            }
        };
        for fd in fds.flatten() {
            let link = match fs::read_link(fd.path()) {
                Ok(link) => link,
                Err(e) => {
                    denied |= e.kind() == io::ErrorKind::PermissionDenied;
                    continue;
                }
            };
            readable = true;
            if let Some(inode) = link
                .to_str()
                .and_then(|s| s.strip_prefix("socket:["))
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.parse::<u64>().ok())
            {
                owners.entry(inode).or_insert((pid, owner));
            }
        }
    }
    if denied && !readable {
        return Err(io::Error::other("Cannot read process sockets"));
    }
    Ok(owners)
}

pub(super) struct Socket {
    pub inode: u64,
    pub protocol: &'static str,
    pub local: SocketAddr,
    pub peer: SocketAddr,
}

// /proc/net stores addresses in native-endian 32-bit words, including IPv6.
fn endpoint(value: &str) -> Option<SocketAddr> {
    let (address, port) = value.split_once(':')?;
    let word = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::to_ne_bytes);
    let ip = match address.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(address)?)),
        32 => {
            let mut bytes = [0; 16];
            let (words, _) = bytes.as_chunks_mut::<4>();
            let (hex, _) = address.as_bytes().as_chunks::<8>();
            for (chunk, hex) in words.iter_mut().zip(hex) {
                *chunk = word(std::str::from_utf8(hex).ok()?)?;
            }
            IpAddr::V6(Ipv6Addr::from(bytes)).to_canonical()
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

fn parse(line: &str, protocol: &'static str, owners: &Owners<'_>) -> Option<Socket> {
    let mut fields = line.split_ascii_whitespace().skip(1);
    let local = fields.next()?;
    let peer = fields.next()?;
    let state = fields.next()?;
    if protocol == "TCP" && !matches!(state, "01" | "0A") {
        return None;
    }
    let inode = fields.nth(5)?.parse().ok()?;
    if !owners.contains_key(&inode) {
        return None;
    }
    Some(Socket {
        inode,
        protocol,
        local: endpoint(local)?,
        peer: endpoint(peer)?,
    })
}

pub(super) fn sockets(owners: &Owners<'_>) -> io::Result<Vec<Socket>> {
    let mut result = Vec::new();
    if owners.is_empty() {
        return Ok(result);
    }
    let mut line = String::new();
    for (file, protocol) in [
        ("tcp", "TCP"),
        ("tcp6", "TCP"),
        ("udp", "UDP"),
        ("udp6", "UDP"),
    ] {
        let mut table = match fs::File::open(format!("/proc/net/{file}")) {
            Ok(table) => BufReader::new(table),
            Err(e) if e.kind() == io::ErrorKind::NotFound && file.ends_with('6') => continue,
            Err(e) => return Err(e),
        };
        loop {
            line.clear();
            if table.read_line(&mut line)? == 0 {
                break;
            }
            if let Some(socket) = parse(&line, protocol, owners) {
                result.push(socket);
            }
        }
    }
    result.sort_unstable_by_key(|s| {
        (
            s.peer.port() != 0,
            s.local.port(),
            s.protocol,
            s.peer,
            s.inode,
        )
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ipv4_ipv6_and_mapped_addresses() {
        let local = u32::from_ne_bytes([127, 0, 0, 1]);
        assert_eq!(
            endpoint(&format!("{local:08X}:1F90")).unwrap().to_string(),
            "127.0.0.1:8080"
        );
        let v6 = u32::from_ne_bytes([0, 0, 0, 1]);
        assert_eq!(
            endpoint(&format!("{v6:032X}:01BB")).unwrap().to_string(),
            "[::1]:443"
        );
        let mapped = u32::from_ne_bytes([0, 0, 255, 255]);
        assert_eq!(
            endpoint(&format!("{mapped:024X}{local:08X}:0050"))
                .unwrap()
                .to_string(),
            "127.0.0.1:80"
        );
        assert!(endpoint("invalid").is_none());
    }

    #[test]
    fn detects_only_live_owned_tcp_and_udp_sockets() {
        let owner = Owner {
            pane: "pane-1",
            app: None,
            name: None,
        };
        let mut owners = Owners::default();
        owners.insert(42, (1, owner));
        let line = "0: 00000000:1F90 00000000:0000 0A 0:0 00:0 0 1000 0 42 1";
        assert_eq!(parse(line, "TCP", &owners).unwrap().local.port(), 8080);
        assert!(parse(&line.replace(" 42 ", " 43 "), "TCP", &owners).is_none());
        assert!(parse(&line.replace(" 0A ", " 06 "), "TCP", &owners).is_none());
        assert!(parse(&line.replace(" 0A ", " 07 "), "UDP", &owners).is_some());
        assert!(parse("incomplete", "UDP", &owners).is_none());
    }
}
