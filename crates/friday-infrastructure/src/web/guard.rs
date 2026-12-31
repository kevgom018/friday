//! Keeps the page reader on the public internet. A name is resolved here, every address it has
//! is checked, and the connection goes to exactly those: it's never resolved a second time, so
//! a name that changes its answer in between (DNS rebinding) gains nothing.

use std::error::Error;
use std::fmt;
use std::net::{IpAddr, SocketAddr, UdpSocket};

use friday_domain::web::{WebAddress, is_public};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// The name or address leads somewhere Friday never goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inside;

impl fmt::Display for Inside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("that address leads to this computer or a private network, and Friday only opens public pages")
    }
}

impl Error for Inside {}

impl Inside {
    /// Whether this is why a request failed, however deep in the error it is.
    pub fn caused(err: &(dyn Error + 'static)) -> bool {
        let mut cause = Some(err);
        while let Some(err) = cause {
            if err.is::<Self>() {
                return true;
            }
            cause = err.source();
        }
        false
    }
}

/// What the tests replace: who answers for a name, and which addresses are fine.
#[derive(Clone, Copy)]
pub struct Guard {
    #[cfg(test)]
    pub answers: fn(&str) -> Vec<IpAddr>,
    #[cfg(test)]
    pub allowed: fn(IpAddr) -> bool,
}

impl Guard {
    #[cfg(not(test))]
    pub fn new() -> Self {
        Self {}
    }

    /// For an address written as numbers, which is never resolved.
    pub fn check(&self, address: &WebAddress) -> Result<(), Inside> {
        match address.ip() {
            Some(ip) => self.check_ip(ip),
            None => Ok(()),
        }
    }

    fn check_ip(&self, ip: IpAddr) -> Result<(), Inside> {
        if self.allows(ip) && !is_ours(ip) {
            Ok(())
        } else {
            Err(Inside)
        }
    }

    #[cfg(not(test))]
    fn allows(&self, ip: IpAddr) -> bool {
        is_public(ip)
    }

    #[cfg(test)]
    fn allows(&self, ip: IpAddr) -> bool {
        is_public(ip) || (self.allowed)(ip)
    }

    #[cfg(not(test))]
    async fn look_up(&self, name: &str) -> std::io::Result<Vec<IpAddr>> {
        // The port doesn't matter; the connection uses the address's own.
        Ok(tokio::net::lookup_host((name, 0))
            .await?
            .map(|found| found.ip())
            .collect())
    }

    #[cfg(test)]
    async fn look_up(&self, name: &str) -> std::io::Result<Vec<IpAddr>> {
        Ok((self.answers)(name))
    }
}

/// Whether a public address is this computer's own, or on its network: at home, IPv6 gives
/// every device a public one. Connecting a UDP socket sends nothing. It only asks the system
/// which of our addresses it would use to get there.
fn is_ours(ip: IpAddr) -> bool {
    if ip.is_loopback() {
        return false; // not public, so already refused (and allowed in tests)
    }
    let any: SocketAddr = match ip {
        IpAddr::V4(_) => ([0, 0, 0, 0], 0).into(),
        IpAddr::V6(_) => ([0u16; 8], 0).into(),
    };
    let from = UdpSocket::bind(any).and_then(|socket| {
        socket.connect((ip, 443))?;
        socket.local_addr()
    });
    match (from.map(|from| from.ip()), ip) {
        (Ok(IpAddr::V6(from)), IpAddr::V6(ip)) => from.segments()[..4] == ip.segments()[..4],
        (Ok(from), ip) => from == ip,
        // No way there, so connecting fails as well.
        (Err(_), _) => false,
    }
}

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let guard = *self;
        Box::pin(async move {
            let found = guard.look_up(name.as_str()).await?;
            // All of them: a name with one address inside isn't an honest public site.
            for ip in &found {
                guard.check_ip(*ip)?;
            }
            let addresses: Addrs = Box::new(found.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addresses)
        })
    }
}
