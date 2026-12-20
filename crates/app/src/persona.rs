//! tile-avatars (2026-12-17): who a person is on screen — the ONE rule for "which picture and which name for this person
//! here", and the retry rule for a picture fetch that failed. The call tiles (call_ctl), the member list and timeline
//! (room.rs), the room list's faces (bridge/nav) and your own picture (settings) follow it, so a change reaches all of them
//! the same way. The tile's picture size is qml/TilePicture.qml. Byte-identical vectors with Tin Hat Web
//! (src/core/matrix/persona.ts): testvectors/persona/vectors.json.

/// An mxc:// URI with a valid server and media id (the web's parseMxc: the same character sets), else "".
pub fn valid_picture(v: Option<&str>) -> String {
    let Some(s) = v else { return String::new() };
    let Some(rest) = s.strip_prefix("mxc://") else { return String::new() };
    let Some(slash) = rest.find('/') else { return String::new() };
    if slash == 0 || slash == rest.len() - 1 {
        return String::new();
    }
    let server = &rest[..slash];
    // the whole rest is the media id (review r1): a query or fragment would be fetched as part of the key and fail forever
    let media = &rest[slash + 1..];
    // server name = a host (DNS name, IPv4, or [IPv6]) and an optional :port of digits (review r2: "a.test:abc" passed)
    let (host, port, v6) = match server.strip_prefix('[') {
        Some(inner) => match inner.split_once(']') {
            Some((h, "")) => (h, None, true),
            Some((h, rest)) => match rest.strip_prefix(':') {
                Some(p) => (h, Some(p), true),
                None => ("", None, true),
            },
            None => ("", None, true),
        },
        None => match server.rsplit_once(':') {
            Some((h, p)) => (h, Some(p), false),
            None => (server, None, false),
        },
    };
    // a real IPv6 literal and a port 0-65535 (review r3: "[dead]" and ":65536" passed); web the same
    let host_ok = !host.is_empty()
        && if v6 { host.parse::<std::net::Ipv6Addr>().is_ok() } else { host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) };
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535));
    let server_ok = host_ok && port_ok;
    let media_ok = !media.is_empty() && media.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if server_ok && media_ok { s.to_string() } else { String::new() }
}

/// The member event as the rule sees it: its avatar_url / displayname when they are strings (`None` = absent or not a
/// string). `member: None` in [`picture_for`] = the client doesn't have the person's member event yet.
#[derive(Clone, Debug, Default)]
pub struct PersonState {
    pub avatar_url: Option<String>,
    pub displayname: Option<String>,
}

/// The room's member event decides when it is known (no picture there = no picture, never an older one); only an unknown
/// member event falls back to the global profile.
pub fn picture_for(member: Option<&PersonState>, profile: Option<&PersonState>) -> String {
    match (member, profile) {
        (Some(m), _) => valid_picture(m.avatar_url.as_deref()),
        (None, Some(p)) => valid_picture(p.avatar_url.as_deref()),
        (None, None) => String::new(),
    }
}

/// `@ana:server` → `ana` (a port in the server stays out of it).
pub fn localpart(user_id: &str) -> String {
    let s = user_id.strip_prefix('@').unwrap_or(user_id);
    s.split(':').next().unwrap_or(s).to_string()
}

/// White space trimmed from both ends of a name: exactly ECMAScript's (the web's `trim()` and `\s`), so both apps
/// agree (Rust's `trim` differs: it strips U+0085 and keeps U+FEFF).
fn is_name_space(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000D}' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}'
        | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// Characters that show nothing: a name made only of them is no name (matrix-js-sdk's removeHiddenChars set).
fn is_hidden_in_name(c: char) -> bool {
    is_name_space(c)
        || matches!(c, '\u{2000}'..='\u{200F}' | '\u{202A}'..='\u{202F}' | '\u{0300}'..='\u{036F}' | '\u{061C}' | '\u{2800}'
            | '\u{2062}'..='\u{2063}')
}

/// A display name as it is shown (the SDK's cleanup, vectors `rules.name`): the direction overrides U+202D / U+202E are
/// removed (they would turn the rest of the line around), white space is trimmed from both ends, and a name with nothing
/// visible left is no name (`None`: the caller falls back).
pub fn clean_name(v: &str) -> Option<String> {
    let s: String = v.chars().filter(|&c| c != '\u{202D}' && c != '\u{202E}').collect();
    let s = s.trim_matches(is_name_space);
    if s.chars().all(is_hidden_in_name) {
        None
    } else {
        Some(s.to_string())
    }
}

/// The member event's display name; else (member event unknown) the profile's; else the localpart. Names are cleaned
/// (clean_name); a member event whose name cleans to nothing gives the localpart, not the profile's name.
pub fn name_for(user_id: &str, member: Option<&PersonState>, profile: Option<&PersonState>) -> String {
    let clean = |v: Option<&String>| v.and_then(|s| clean_name(s));
    let n = match member {
        Some(m) => clean(m.displayname.as_ref()),
        None => profile.and_then(|p| clean(p.displayname.as_ref())),
    };
    n.unwrap_or_else(|| localpart(user_id))
}

/// How a failed picture fetch is retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailKind {
    Transient,
    Permanent,
}

/// HTTP status of a failed picture fetch → how it is retried. 0 = no answer; -1 = the bytes aren't a picture we draw.
pub fn classify_failure(status: i32) -> FailKind {
    if status == 0 || status == 401 || status == 408 || status == 425 || status == 429 || status >= 500 {
        FailKind::Transient
    } else {
        FailKind::Permanent
    }
}

/// Seconds before failed fetch number `attempt` (1 = the first failure) is tried again.
pub fn retry_delay_seconds(kind: FailKind, attempt: u32) -> u64 {
    match kind {
        FailKind::Permanent => 600,
        FailKind::Transient => 2u64.saturating_pow(attempt.clamp(1, 16)).min(60),
    }
}

/// Did this sync response carry a member event whose state_key is `user_id`, in any joined room (state block or a state
/// event in the timeline)? A global profile change arrives as a new member event in every room the person is in.
pub fn sync_touches_member(response: &matrix_sdk::sync::SyncResponse, user_id: &str) -> bool {
    use matrix_sdk::sync::State;
    let is_it = |ty: Option<String>, key: Option<String>| ty.as_deref() == Some("m.room.member") && key.as_deref() == Some(user_id);
    response.rooms.joined.values().any(|up| {
        let state = match &up.state {
            State::Before(e) | State::After(e) => e,
        };
        state.iter().any(|r| is_it(r.get_field::<String>("type").ok().flatten(), r.get_field::<String>("state_key").ok().flatten()))
            || up.timeline.events.iter().any(|ev| {
                is_it(ev.raw().get_field::<String>("type").ok().flatten(), ev.raw().get_field::<String>("state_key").ok().flatten())
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const V: &str = include_str!("../../../testvectors/persona/vectors.json");

    fn state(v: &serde_json::Value) -> Option<PersonState> {
        if v.is_null() {
            return None;
        }
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
        Some(PersonState { avatar_url: s("avatar_url"), displayname: s("displayname") })
    }

    #[test]
    fn persona_picture_and_name_vectors() {
        let v: serde_json::Value = serde_json::from_str(V).unwrap();
        let cases = v["picture"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let m = state(&c["member"]);
            let p = state(&c["profile"]);
            assert_eq!(picture_for(m.as_ref(), p.as_ref()), c["picture"].as_str().unwrap(), "picture: {}", c["name"]);
            assert_eq!(name_for(c["user"].as_str().unwrap(), m.as_ref(), p.as_ref()), c["display"].as_str().unwrap(), "name: {}", c["name"]);
        }
    }

    #[test]
    fn persona_clean_name_vectors() {
        let v: serde_json::Value = serde_json::from_str(V).unwrap();
        let cases = v["cleanName"].as_array().unwrap();
        assert!(cases.len() >= 8);
        for c in cases {
            let want = c["clean"].as_str().map(|s| s.to_string());
            assert_eq!(clean_name(c["raw"].as_str().unwrap()), want, "cleanName: {}", c["name"]);
        }
    }

    #[test]
    fn persona_retry_vectors() {
        let v: serde_json::Value = serde_json::from_str(V).unwrap();
        for c in v["retry"]["classify"].as_array().unwrap() {
            let want = if c["kind"] == "transient" { FailKind::Transient } else { FailKind::Permanent };
            assert_eq!(classify_failure(c["status"].as_i64().unwrap() as i32), want, "status {}", c["status"]);
        }
        for c in v["retry"]["delay"].as_array().unwrap() {
            let kind = if c["kind"] == "transient" { FailKind::Transient } else { FailKind::Permanent };
            assert_eq!(retry_delay_seconds(kind, c["attempt"].as_u64().unwrap() as u32), c["seconds"].as_u64().unwrap(), "{} #{}", c["kind"], c["attempt"]);
        }
    }
}
