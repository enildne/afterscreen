//! Find Afterscreen receivers (`_afterscreen._tcp`) with mDNS. Works without Avahi.

use afterscreen_protocol::BONJOUR_TYPE;
use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receiver {
    /// Instance name as advertised (the Mac's display name).
    pub name: String,
    pub host: String,
    pub port: u16,
    pub addrs: Vec<IpAddr>,
    /// TXT `id`: the receiver's device id.
    pub id: Option<String>,
    pub model: Option<String>,
    /// TXT `panel`, e.g. `5120x2880`.
    pub panel: Option<String>,
}

impl Receiver {
    /// Prefer link-local IPv4 (a direct cable), then other IPv4, then IPv6.
    pub fn best_addr(&self) -> Option<IpAddr> {
        let rank = |a: &IpAddr| match a {
            IpAddr::V4(v) if v.octets()[..2] == [169, 254] => 0,
            IpAddr::V4(_) => 1,
            IpAddr::V6(v) if (v.segments()[0] & 0xffc0) == 0xfe80 => 3, // needs a scope id
            IpAddr::V6(_) => 2,
        };
        self.addrs.iter().min_by_key(|a| rank(a)).copied()
    }

    pub fn ipv4(&self) -> Vec<Ipv4Addr> {
        self.addrs.iter().filter_map(|a| if let IpAddr::V4(v) = a { Some(*v) } else { None }).collect()
    }
}

/// Browse for `window`, returning every receiver that resolved.
pub fn browse(window: Duration) -> Result<Vec<Receiver>, String> {
    let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
    let rx = daemon.browse(&format!("{BONJOUR_TYPE}.local.")).map_err(|e| e.to_string())?;
    let end = Instant::now() + window;
    let mut found: BTreeMap<String, Receiver> = BTreeMap::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let key = info.get_fullname().to_string();
                let name = key.split('.').next().unwrap_or(&key).to_string();
                let r = found.entry(key).or_insert_with(|| Receiver {
                    name, host: info.get_hostname().trim_end_matches('.').to_string(),
                    port: info.get_port(), addrs: vec![], id: None, model: None, panel: None,
                });
                r.port = info.get_port();
                for a in info.get_addresses() {
                    let a = *a;
                    if !r.addrs.contains(&a) {
                        r.addrs.push(a);
                    }
                }
                let txt = |k: &str| info.get_property_val_str(k).map(str::to_string);
                r.id = txt("id").or(r.id.take());
                r.model = txt("model").or(r.model.take());
                r.panel = txt("panel").or(r.panel.take());
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    Ok(found.into_values().collect())
}
