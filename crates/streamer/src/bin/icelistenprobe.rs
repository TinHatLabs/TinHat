//! icelistenprobe — Tin Hat 12.2.3 (win-share-1223) gate: does an ICE gathering run open a LISTENING TCP socket on a non-loopback
//! address? That listen is what raises the Windows Firewall "allow access" prompt (the 2026-11-26 bench: it took focus
//! mid-game and minimized a fullscreen game). One PeerConnection with a data channel, a local offer, gathering
//! continually for PROBE_SECS (default 6), then the probe lists:
//!   * the host candidates by transport (udp / tcp passive / tcp active),
//!   * this process's TCP sockets in LISTEN state (`netstat -ano -p TCP` / `-p TCPv6` on Windows, `ss -ltnp` elsewhere).
//! Exit 0 = no passive TCP candidate and no non-loopback listener; 1 = either seen (the plant: TINHAT_ICE_TCP_LISTEN=1,
//! which webrtc-sys honours on Windows); 2 = the probe itself failed. PROBE_HOLD_SECS keeps the process alive afterwards
//! (time for a console screendump of a firewall prompt).
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use livekit::webrtc::data_channel::DataChannelInit;
use livekit::webrtc::peer_connection::OfferOptions;
use livekit::webrtc::peer_connection_factory::{ContinualGatheringPolicy, PeerConnectionFactory, RtcConfiguration};

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    struct T(std::thread::Thread);
    impl Wake for T {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(T(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park_timeout(Duration::from_millis(50));
    }
}

fn env_secs(k: &str, d: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// This process's listening TCP sockets as "addr:port" strings.
fn own_listeners() -> Result<Vec<String>, String> {
    let pid = std::process::id().to_string();
    let mut out = Vec::new();
    #[cfg(windows)]
    for proto in ["TCP", "TCPv6"] {
        let o = std::process::Command::new("netstat").args(["-ano", "-p", proto]).output().map_err(|e| e.to_string())?;
        let what = format!("netstat -p {proto}");
        out.extend(parse_netstat(&what, o.status.success(), o.status.code(), &o.stdout, &o.stderr, &pid)?);
    }
    #[cfg(not(windows))]
    {
        let o = std::process::Command::new("ss").args(["-ltnpH"]).output().map_err(|e| e.to_string())?;
        out.extend(parse_ss(o.status.success(), o.status.code(), &o.stdout, &o.stderr, &pid)?);
    }
    Ok(out)
}

/// One `netstat -ano -p TCP|TCPv6` run -> the LISTENING sockets of `pid`. Review (round 2): a listing that failed must
/// never read as "no listeners" (a false PASS): a failed exit, no "Proto" header line, or ANY diagnostic on stderr
/// (netstat can print the header and then report an enumeration failure there) is a probe error.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_netstat(
    what: &str,
    ok: bool,
    code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    pid: &str,
) -> Result<Vec<String>, String> {
    let text = String::from_utf8_lossy(stdout);
    let header = text.lines().any(|l| l.split_whitespace().next() == Some("Proto"));
    if !ok || !header || !stderr.is_empty() {
        return Err(format!(
            "{what} failed: status {code:?}, header {header}, stderr {:?}",
            String::from_utf8_lossy(stderr)
        ));
    }
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 5 && f[3] == "LISTENING" && f[4] == pid {
            out.push(f[1].to_string());
        }
    }
    Ok(out)
}

/// One `ss -ltnpH` run -> the listening sockets of `pid`. Review: ss can exit 0 with nothing on stdout and "Cannot open
/// netlink socket" on stderr, so anything on stderr is a probe error too.
#[cfg_attr(windows, allow(dead_code))]
fn parse_ss(ok: bool, code: Option<i32>, stdout: &[u8], stderr: &[u8], pid: &str) -> Result<Vec<String>, String> {
    if !ok || !stderr.is_empty() {
        return Err(format!("ss -ltnpH failed: status {code:?}, stderr {:?}", String::from_utf8_lossy(stderr)));
    }
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(stdout).lines() {
        if line.contains(&format!("pid={pid},")) {
            if let Some(a) = line.split_whitespace().nth(3) {
                out.push(a.to_string());
            }
        }
    }
    Ok(out)
}

fn is_loopback(addr: &str) -> bool {
    addr.starts_with("127.") || addr.starts_with("[::1]")
}

fn main() {
    let secs = env_secs("PROBE_SECS", 6);
    let hold = env_secs("PROBE_HOLD_SECS", 0);
    // 12.2.3 (review): the gate needs its plant, and the plant's switch exists only in a test build (cfg
    // tinhat_env_selftests); a probe built like a release refuses to run instead of passing a gate it cannot fail
    #[cfg(not(tinhat_env_selftests))]
    {
        println!("PROBE_ERROR this probe was built with TINHAT_RELEASE_BUILD=1 (no A/B switches, no plant): build it without");
        std::process::exit(2);
    }
    #[cfg(tinhat_env_selftests)]
    println!(
        "probe: pid {} TINHAT_ICE_TCP_LISTEN={:?} gathering {secs}s",
        std::process::id(),
        std::env::var("TINHAT_ICE_TCP_LISTEN").ok()
    );
    tinhat_streamer::lk_publish::apply_ab_switches();
    let factory = PeerConnectionFactory::default();
    let config = RtcConfiguration {
        continual_gathering_policy: ContinualGatheringPolicy::GatherContinually,
        ..Default::default()
    };
    let pc = match factory.create_peer_connection(config) {
        Ok(pc) => pc,
        Err(e) => {
            println!("PROBE_ERROR create_peer_connection: {e:?}");
            std::process::exit(2);
        }
    };
    let cands: Arc<Mutex<Vec<String>>> = Arc::default();
    let c2 = cands.clone();
    pc.on_ice_candidate(Some(Box::new(move |c| c2.lock().unwrap().push(c.candidate()))));
    if let Err(e) = pc.create_data_channel("probe", DataChannelInit::default()) {
        println!("PROBE_ERROR create_data_channel: {e:?}");
        std::process::exit(2);
    }
    let offer = match block_on(pc.create_offer(OfferOptions::default())) {
        Ok(o) => o,
        Err(e) => {
            println!("PROBE_ERROR create_offer: {e:?}");
            std::process::exit(2);
        }
    };
    if let Err(e) = block_on(pc.set_local_description(offer)) {
        println!("PROBE_ERROR set_local_description: {e:?}");
        std::process::exit(2);
    }
    std::thread::sleep(Duration::from_secs(secs));
    let listeners = match own_listeners() {
        Ok(l) => l,
        Err(e) => {
            println!("PROBE_ERROR listing sockets: {e}");
            std::process::exit(2);
        }
    };
    let cands = cands.lock().unwrap().clone();
    let (mut udp, mut passive, mut active) = (0, 0, 0);
    for c in &cands {
        println!("candidate: {c}");
        let l = c.to_ascii_lowercase();
        if l.contains(" udp ") {
            udp += 1;
        } else if l.contains("tcptype passive") {
            passive += 1;
        } else if l.contains("tcptype active") {
            active += 1;
        }
    }
    for a in &listeners {
        println!("listening: {a}{}", if is_loopback(a) { " (loopback)" } else { "" });
    }
    let open: Vec<&String> = listeners.iter().filter(|a| !is_loopback(a)).collect();
    println!(
        "PROBE_RESULT candidates={} udp={udp} tcp_passive={passive} tcp_active={active} listeners={} non_loopback_listeners={}",
        cands.len(),
        listeners.len(),
        open.len()
    );
    if cands.is_empty() {
        println!("PROBE_ERROR no candidates gathered");
        std::process::exit(2);
    }
    let code = if passive == 0 && open.is_empty() { 0 } else { 1 };
    println!("PROBE_VERDICT {}", if code == 0 { "PASS (no listening TCP socket)" } else { "FAIL (listening TCP socket)" });
    if hold > 0 {
        std::thread::sleep(Duration::from_secs(hold));
    }
    pc.close();
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::{parse_netstat, parse_ss};

    const NETSTAT: &str = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1044\r\n  TCP    192.0.2.31:50123     0.0.0.0:0              LISTENING       4242\r\n  TCP    127.0.0.1:50124        0.0.0.0:0              LISTENING       4242\r\n  TCP    192.0.2.31:50200     198.51.100.7:443            ESTABLISHED     4242\r\n";

    /// Review round 2: the Windows listing is a PASS input only when netstat ran clean: exit 0, its header, nothing on
    /// stderr. A header followed by an enumeration failure on stderr was accepted as "no listeners" before the fix.
    #[test]
    fn netstat_listing_errors_never_read_as_no_listeners() {
        let ok = |out: &str, err: &str| parse_netstat("netstat", true, Some(0), out.as_bytes(), err.as_bytes(), "4242");
        assert_eq!(ok(NETSTAT, ""), Ok(vec!["192.0.2.31:50123".to_string(), "127.0.0.1:50124".to_string()]));
        let header_only = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n";
        assert_eq!(ok(header_only, ""), Ok(vec![]), "a clean listing with none of ours: no listeners");
        assert!(ok(header_only, "The requested operation requires elevation.\r\n").is_err(), "header + stderr diagnostic");
        assert!(ok(NETSTAT, "x").is_err(), "any stderr byte is an error");
        assert!(ok("", "").is_err(), "nothing at all: not a listing");
        assert!(ok("Active Connections\r\n", "").is_err(), "no header line");
        assert!(ok("  TCP  Proto-less 0.0.0.0:0 LISTENING 4242\r\n", "").is_err(), "'Proto' must be the header's first word");
        assert!(parse_netstat("netstat", false, Some(1), NETSTAT.as_bytes(), b"", "4242").is_err(), "a failed exit");
    }

    #[test]
    fn ss_listing_errors_never_read_as_no_listeners() {
        let out = "LISTEN 0 4096 192.0.2.5:40001 0.0.0.0:* users:((\"icelistenprobe\",pid=4242,fd=30))\n\
                   LISTEN 0 4096 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))\n";
        assert_eq!(parse_ss(true, Some(0), out.as_bytes(), b"", "4242"), Ok(vec!["192.0.2.5:40001".to_string()]));
        assert!(parse_ss(true, Some(0), b"", b"Cannot open netlink socket: Permission denied\n", "4242").is_err());
        assert!(parse_ss(false, Some(1), out.as_bytes(), b"", "4242").is_err());
    }
}
