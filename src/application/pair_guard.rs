//! Who may try a pairing code: a device that types a wrong code
//! [`FAILS_TO_BLOCK`] times is held off for [`BLOCK_MS`], and the desktop can
//! unlock it early or block it for good. A caller is recognised by any of
//! three marks — its IP, the id its page keeps, the MAC this machine's ARP
//! table gives that IP — so clearing one does not lift a block. Pure: the
//! server reads and writes `remote-blocks.json`. Rules: `docs/remote.md` →
//! *Pairing*.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Wrong codes in a row that block a caller.
pub const FAILS_TO_BLOCK: u32 = 3;
/// How long a block lasts; also how long a wrong code is remembered.
pub const BLOCK_MS: i64 = 60 * 60 * 1000;
/// Records kept, at most; the oldest ones that block nothing go first.
pub const MAX_RECORDS: usize = 200;

/// A caller that typed a wrong code, as kept on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Offender {
    pub id: String,
    pub ip: String,
    /// The random id the phone page keeps for itself.
    pub device_id: String,
    /// Known only for a caller on this machine's network.
    pub mac: String,
    /// From the user agent ("iPhone", "Android"…), for the Settings list.
    pub kind: String,
    /// Wrong codes in a row, within [`BLOCK_MS`] of each other.
    pub failures: u32,
    pub last_failure_at: i64,
    /// Epoch ms; 0 = not held off.
    pub blocked_until: i64,
    /// Blocked until the desktop lifts it.
    pub banned: bool,
}

/// What the server knows of a caller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    pub ip: String,
    pub device_id: String,
    pub mac: String,
}

impl Offender {
    fn is(&self, c: &Caller) -> bool {
        let same = |a: &str, b: &str| !a.is_empty() && a == b;
        same(&self.ip, &c.ip) || same(&self.device_id, &c.device_id) || same(&self.mac, &c.mac)
    }

    /// Held off right now.
    pub fn blocking(&self, now: i64) -> bool {
        self.banned || self.blocked_until > now
    }
}

/// The caller's address. A connection from this machine — loopback, or the
/// address the server listens on (ngrok forwards to a LAN bind as is) — is a
/// tunnel or a proxy, so its `X-Forwarded-For` names the device: the *last*
/// entry, the one the proxy appended; earlier ones are whatever the device
/// sent. From anywhere else the header is the device's own claim and is ignored.
pub fn caller_ip(
    peer: Option<IpAddr>,
    local: Option<IpAddr>,
    forwarded_for: Option<&str>,
) -> String {
    let Some(peer) = peer else {
        return String::new();
    };
    if peer.is_loopback() || local == Some(peer) {
        if let Some(ip) = forwarded_for
            .and_then(|h| h.rsplit(',').next())
            .and_then(|s| s.trim().parse::<IpAddr>().ok())
        {
            return ip.to_string();
        }
    }
    peer.to_string()
}

/// The page's own id, when it is one the page could have made: 8–64 of
/// `[A-Za-z0-9-]`. Anything else is dropped rather than stored.
pub fn clean_device_id(raw: &str) -> String {
    let s = raw.trim();
    let ok =
        (8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if ok {
        s.to_string()
    } else {
        String::new()
    }
}

/// The MAC in one line of `arp -n <ip>`: `? (192.168.1.23) at a4:83:e7:1:2:3
/// on en0 ifscope [ethernet]`. An incomplete entry is none.
pub fn parse_arp_mac(out: &str) -> Option<String> {
    let after = out.split(" at ").nth(1)?;
    clean_mac(after.split_whitespace().next()?)
}

/// The MAC of `ip` in Linux's `/proc/net/arp` (`IP address  HW type  Flags
/// HW address  Mask  Device`, one row per neighbour). An incomplete row (flags
/// `0x0`, an all-zero address) is none.
pub fn parse_proc_arp(table: &str, ip: &str) -> Option<String> {
    let row = table
        .lines()
        .skip(1)
        .find(|l| l.split_whitespace().next() == Some(ip))?;
    let cols: Vec<&str> = row.split_whitespace().collect();
    if cols.get(2) == Some(&"0x0") {
        return None;
    }
    clean_mac(cols.get(3)?).filter(|m| m != "00:00:00:00:00:00")
}

/// Six hex pairs, lowercased and zero-padded; anything else is none.
fn clean_mac(mac: &str) -> Option<String> {
    let parts: Vec<&str> = mac.split(':').collect();
    let ok = parts.len() == 6
        && parts
            .iter()
            .all(|p| (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_hexdigit()));
    ok.then(|| {
        parts
            .iter()
            .map(|p| format!("{:0>2}", p.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(":")
    })
}

/// Why this caller may not try a code now, in words the phone shows.
pub fn refusal(list: &[Offender], c: &Caller, now: i64) -> Option<String> {
    let o = list.iter().find(|o| o.is(c) && o.blocking(now))?;
    Some(if o.banned {
        "this device is blocked on the desktop — it can be unblocked in Settings → Remote access"
            .to_string()
    } else {
        let mins = ((o.blocked_until - now) as f64 / 60_000.0).ceil().max(1.0) as i64;
        format!(
            "too many wrong codes — try again in {mins} min, or unlock this device on the desktop (Settings → Remote access)"
        )
    })
}

/// Count a wrong code. Returns the new list and whether this one blocked
/// the caller.
pub fn record_failure(
    list: &[Offender],
    c: &Caller,
    kind: &str,
    new_id: &str,
    now: i64,
) -> (Vec<Offender>, bool) {
    let mut next = prune(list, now);
    let at = match next.iter().position(|o| o.is(c)) {
        Some(i) => i,
        None => {
            next.push(Offender {
                id: new_id.to_string(),
                ..Default::default()
            });
            next.len() - 1
        }
    };
    let o = &mut next[at];
    if now - o.last_failure_at > BLOCK_MS {
        o.failures = 0;
    }
    for (mine, theirs) in [
        (&mut o.ip, &c.ip),
        (&mut o.device_id, &c.device_id),
        (&mut o.mac, &c.mac),
    ] {
        if !theirs.is_empty() {
            *mine = theirs.clone();
        }
    }
    if !kind.is_empty() {
        o.kind = kind.to_string();
    }
    o.failures += 1;
    o.last_failure_at = now;
    let blocked = !o.banned && o.failures >= FAILS_TO_BLOCK && o.blocked_until <= now;
    if blocked {
        o.blocked_until = now + BLOCK_MS;
    }
    (prune(&next, now), blocked)
}

/// A right code clears the caller's count; a ban stays.
pub fn record_success(list: &[Offender], c: &Caller) -> Vec<Offender> {
    list.iter()
        .filter(|o| o.banned || !o.is(c))
        .cloned()
        .collect()
}

/// The desktop lifts a block or a ban: the record goes, count and all.
pub fn unlock(list: &[Offender], id: &str) -> Vec<Offender> {
    list.iter().filter(|o| o.id != id).cloned().collect()
}

/// The desktop blocks a caller for good.
pub fn ban(list: &[Offender], id: &str) -> Vec<Offender> {
    list.iter()
        .cloned()
        .map(|mut o| {
            if o.id == id {
                o.banned = true;
            }
            o
        })
        .collect()
}

/// Forget wrong codes nobody needs to remember: no ban, no block, last one
/// older than [`BLOCK_MS`]; then the oldest of what blocks nothing, past
/// [`MAX_RECORDS`].
pub fn prune(list: &[Offender], now: i64) -> Vec<Offender> {
    let mut keep: Vec<Offender> = list
        .iter()
        .filter(|o| o.blocking(now) || now - o.last_failure_at <= BLOCK_MS)
        .cloned()
        .collect();
    while keep.len() > MAX_RECORDS {
        let oldest = keep
            .iter()
            .enumerate()
            .filter(|(_, o)| !o.blocking(now))
            .min_by_key(|(_, o)| o.last_failure_at)
            .map(|(i, _)| i);
        match oldest {
            Some(i) => {
                keep.remove(i);
            }
            None => break,
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller(ip: &str, dev: &str) -> Caller {
        Caller {
            ip: ip.into(),
            device_id: dev.into(),
            mac: String::new(),
        }
    }

    #[test]
    fn three_wrong_codes_hold_a_caller_off_for_an_hour() {
        let c = caller("192.168.1.9", "dev-aaaaaaaa");
        let (l, b1) = record_failure(&[], &c, "iPhone", "r1", 1_000);
        let (l, b2) = record_failure(&l, &c, "iPhone", "r2", 2_000);
        assert!(!b1 && !b2);
        assert_eq!(refusal(&l, &c, 2_000), None);
        let (l, b3) = record_failure(&l, &c, "iPhone", "r3", 3_000);
        assert!(b3);
        assert_eq!(l.len(), 1, "one record per caller");
        assert_eq!(l[0].id, "r1");
        assert!(refusal(&l, &c, 3_000).unwrap().contains("60 min"));
        assert!(refusal(&l, &c, 3_000 + BLOCK_MS - 60_000)
            .unwrap()
            .contains("1 min"));
        assert_eq!(
            refusal(&l, &c, 3_000 + BLOCK_MS + 1),
            None,
            "the hour passes"
        );
    }

    #[test]
    fn a_block_follows_any_one_of_the_marks() {
        let c = caller("10.0.0.5", "dev-aaaaaaaa");
        let mut l = Vec::new();
        for t in 0..3 {
            l = record_failure(&l, &c, "", "r", t).0;
        }
        assert!(
            refusal(&l, &caller("10.0.0.5", "dev-bbbbbbbb"), 10).is_some(),
            "a new page id"
        );
        assert!(
            refusal(&l, &caller("10.0.0.6", "dev-aaaaaaaa"), 10).is_some(),
            "a new address"
        );
        assert!(refusal(&l, &caller("10.0.0.6", "dev-bbbbbbbb"), 10).is_none());
        let mut mac = c.clone();
        mac.mac = "a4:83:e7:01:02:03".into();
        let l = record_failure(&l, &mac, "", "r", 11).0;
        let other = Caller {
            mac: "a4:83:e7:01:02:03".into(),
            ..caller("10.0.0.7", "")
        };
        assert!(
            refusal(&l, &other, 12).is_some(),
            "the same hardware on a new address"
        );
    }

    #[test]
    fn old_wrong_codes_are_forgotten_and_a_right_one_clears_the_count() {
        let c = caller("1.2.3.4", "");
        let l = record_failure(&[], &c, "", "r", 0).0;
        let l = record_failure(&l, &c, "", "r", 1).0;
        let (l, blocked) = record_failure(&l, &c, "", "r", BLOCK_MS + 10);
        assert!(!blocked, "an hour apart: the count started over");
        assert_eq!(l[0].failures, 1);
        assert!(record_success(&l, &c).is_empty());
        assert!(prune(&l, 3 * BLOCK_MS).is_empty());
    }

    #[test]
    fn the_mac_unlocks_or_bans_and_a_ban_outlives_everything() {
        let c = caller("1.2.3.4", "dev-aaaaaaaa");
        let l = record_failure(&[], &c, "", "r1", 0).0;
        let l = ban(&l, "r1");
        assert!(refusal(&l, &c, 0)
            .unwrap()
            .contains("blocked on the desktop"));
        assert_eq!(
            record_success(&l, &c).len(),
            1,
            "a right code does not lift a ban"
        );
        assert_eq!(prune(&l, 100 * BLOCK_MS).len(), 1);
        assert!(refusal(&unlock(&l, "r1"), &c, 0).is_none());
    }

    #[test]
    fn the_record_list_stays_bounded_and_keeps_its_blocks() {
        let mut l = Vec::new();
        for i in 0..(MAX_RECORDS as i64 + 20) {
            l = record_failure(
                &l,
                &caller(&format!("10.1.{}.{}", i / 250, i % 250), ""),
                "",
                &i.to_string(),
                i,
            )
            .0;
        }
        assert_eq!(l.len(), MAX_RECORDS);
        let oldest = l
            .iter()
            .min_by_key(|o| o.last_failure_at)
            .unwrap()
            .id
            .clone();
        let l = ban(&l, &oldest);
        let l = prune(
            &record_failure(&l, &caller("9.9.9.9", ""), "", "x", 1_000).0,
            1_000,
        );
        assert!(l.len() <= MAX_RECORDS);
        assert!(
            l.iter().any(|o| o.id == oldest && o.banned),
            "a ban is never pruned"
        );
    }

    #[test]
    fn only_a_local_proxy_may_name_the_caller() {
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        let lan: IpAddr = "192.168.1.9".parse().unwrap();
        assert_eq!(
            caller_ip(Some(lo), None, Some("6.6.6.6, 203.0.113.4")),
            "203.0.113.4"
        );
        assert_eq!(caller_ip(Some(lo), None, None), "127.0.0.1");
        assert_eq!(caller_ip(Some(lo), None, Some("garbage")), "127.0.0.1");
        assert_eq!(
            caller_ip(Some(lan), None, Some("203.0.113.4")),
            "192.168.1.9",
            "a device's own claim"
        );
        assert_eq!(caller_ip(None, None, Some("203.0.113.4")), "");
        // ngrok forwarding to a LAN bind connects from the server's own address.
        assert_eq!(
            caller_ip(Some(lan), Some(lan), Some("203.0.113.4")),
            "203.0.113.4"
        );
    }

    /// The own-server tunnel: `ssh -R` delivers every request from loopback,
    /// behind a proxy on the server that appends the address it saw.
    #[test]
    fn behind_the_ssh_tunnel_each_device_keeps_its_own_address() {
        let lo: IpAddr = "::1".parse().unwrap();
        assert_eq!(
            caller_ip(Some(lo), None, Some("198.51.100.7")),
            "198.51.100.7"
        );
        assert_eq!(
            caller_ip(Some(lo), None, Some("198.51.100.8")),
            "198.51.100.8",
            "two devices are two callers"
        );
        // A header the device sent itself comes first, and is not believed.
        assert_eq!(
            caller_ip(Some(lo), None, Some("127.0.0.1, 10.0.0.1, 198.51.100.7")),
            "198.51.100.7"
        );
        // A proxy that forwards no address makes every device one caller:
        // three wrong codes then block them all, never none.
        assert_eq!(caller_ip(Some(lo), None, None), "::1");
    }

    #[test]
    fn page_ids_and_arp_answers_are_checked() {
        assert_eq!(clean_device_id(" 0f3a-9c21-77 "), "0f3a-9c21-77");
        for bad in [
            "short",
            "has space here",
            "../../etc/passwd",
            &"a".repeat(65),
        ] {
            assert_eq!(clean_device_id(bad), "", "{bad}");
        }
        assert_eq!(
            parse_arp_mac("? (192.168.1.23) at a4:83:e7:1:2:3 on en0 ifscope [ethernet]")
                .as_deref(),
            Some("a4:83:e7:01:02:03")
        );
        assert_eq!(
            parse_arp_mac("? (192.168.1.23) at (incomplete) on en0 ifscope [ethernet]"),
            None
        );
        assert_eq!(
            parse_arp_mac("192.168.1.23 (192.168.1.23) -- no entry"),
            None
        );
        let table = "IP address       HW type     Flags       HW address            Mask     Device\n\
                     192.168.1.23     0x1         0x2         A4:83:E7:01:02:03     *        wlp2s0\n\
                     192.168.1.30     0x1         0x0         00:00:00:00:00:00     *        wlp2s0\n";
        assert_eq!(
            parse_proc_arp(table, "192.168.1.23").as_deref(),
            Some("a4:83:e7:01:02:03")
        );
        assert_eq!(parse_proc_arp(table, "192.168.1.30"), None);
        assert_eq!(parse_proc_arp(table, "192.168.1.2"), None);
    }
}
