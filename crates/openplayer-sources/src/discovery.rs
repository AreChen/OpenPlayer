use crate::{Error, Result, Server, http::endpoint};
use serde::Deserialize;
use std::{
    io::ErrorKind,
    net::UdpSocket,
    time::{Duration, Instant},
};

/// Explicitly opt into a single Jellyfin LAN scan when adding a connection.
/// Candidates are untrusted. Let the user choose an address before logging in.
pub fn discover_jellyfin() -> Result<Vec<Server>> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|_| Error::Offline)?;
    socket.set_broadcast(true).map_err(|_| Error::Offline)?;
    socket
        .send_to(b"Who is JellyfinServer?", "255.255.255.255:7359")
        .map_err(|_| Error::Offline)?;
    let mut servers = Vec::<Server>::new();
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut buffer = [0; 4096];
    while servers.len() < 64 {
        let timeout = deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() {
            break;
        }
        socket
            .set_read_timeout(Some(timeout))
            .map_err(|_| Error::Offline)?;
        match socket.recv_from(&mut buffer) {
            Ok((len, _)) => {
                if let Some(server) = candidate(&buffer[..len])
                    && !servers.iter().any(|s| s.endpoint == server.endpoint)
                {
                    servers.push(server);
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                break;
            }
            Err(_) => return Err(Error::Offline),
        }
    }
    Ok(servers)
}

fn candidate(datagram: &[u8]) -> Option<Server> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Reply {
        name: String,
        address: String,
    }
    let reply: Reply = serde_json::from_slice(datagram).ok()?;
    let name = reply.name.trim();
    if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return None;
    }
    Some(Server {
        name: name.to_owned(),
        endpoint: endpoint(&reply.address).ok()?.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_discovery_datagrams_without_contacting_hosts() {
        assert!(candidate(br#"{"Name":"TV","Address":"http://192.168.1.2:8096"}"#).is_some());
        assert!(candidate(br#"{"Name":"TV","Address":"file:///private"}"#).is_none());
        assert!(candidate(br#"{"Name":"TV","Address":"http://name:password@example"}"#).is_none());
        assert!(candidate(b"non-json").is_none());
    }
}
