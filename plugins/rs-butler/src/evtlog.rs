//! The Windows event logs, tailed: what is new since the last look at the System and Application channels, errors and critical
//! entries only. The documented EvtQuery / EvtNext / EvtRender calls, one query a minute; nothing to subscribe to, no
//! administrator rights (the Security log needs them and is not read).
use std::collections::HashMap;
use windows_sys::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender, EvtRenderEventXml,
};

pub const LOGS: [&str; 2] = ["System", "Application"];
/// Critical (1) and error (2), as an XPath filter: the level names are not accepted, the numbers are.
pub const ERRORS: &str = "*[System[(Level=1 or Level=2)]]";
/// The boot's own marks in the System channel, readable without administrator rights (the Diagnostics-Performance log that
/// measures boots is not): the kernel's start (Kernel-General 12), the boot type (Kernel-Boot 27), the first logon (Winlogon 7001).
pub const BOOT_MARKS: &str = "*[System[(Provider[@Name='Microsoft-Windows-Kernel-General'] and EventID=12) or (Provider[@Name='Microsoft-Windows-Kernel-Boot'] and EventID=27) or (Provider[@Name='Microsoft-Windows-Winlogon'] and EventID=7001)]]";
const BATCH: usize = 64;
const PER_PULL: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub log: &'static str,
    pub record: u64,
    /// Unix seconds.
    pub t: u64,
    pub provider: String,
    pub id: u32,
    pub level: u8,
    /// What the publisher says happened, in the machine's language; empty when it cannot be rendered.
    pub message: String,
    /// The event's own values: named when the publisher names them, else by position.
    pub data: Vec<(String, String)>,
}

impl Event {
    /// The first `n` values joined, for a prompt or a ledger line.
    pub fn data_line(&self, max: usize) -> String {
        self.data.iter().take(12).map(|(k, v)| if k.chars().all(|c| c.is_ascii_digit()) { v.clone() } else { format!("{k}={v}") }).collect::<Vec<_>>().join(", ").chars().take(max).collect()
    }
}

/// What has been seen already, per channel: its newest record number.
#[derive(Default)]
pub struct Tail {
    seen: HashMap<&'static str, u64>,
}

impl Tail {
    /// Starts where the logs are now: what is already there is history, not news.
    pub fn from_now() -> Self {
        let mut t = Self::default();
        t.seed();
        t
    }

    /// Starts from scratch, so the newest errors are pulled again (one pass: `--once` shows them).
    pub fn from_start() -> Self {
        Self::default()
    }

    pub fn seed(&mut self) {
        for log in LOGS {
            if let Some(n) = query(log, "*", 1).first().and_then(|x| parse(x, log)) {
                self.seen.insert(log, n.record);
            }
        }
    }

    /// Everything new, oldest first.
    pub fn pull(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        for log in LOGS {
            let seen = self.seen.get(log).copied();
            let mut newest = seen.unwrap_or(0);
            let mut fresh: Vec<Event> = Vec::new();
            for xml in query(log, ERRORS, PER_PULL) {
                let Some(ev) = parse(&xml, log) else { continue };
                match seen {
                    Some(s) if ev.record <= s => break, // newest first: the rest was seen
                    _ => {}
                }
                newest = newest.max(ev.record);
                fresh.push(ev);
            }
            fresh.reverse();
            if newest > 0 {
                self.seen.insert(log, newest);
            }
            out.append(&mut fresh);
        }
        out
    }
}

/// The newest `max` events a channel has for `xpath`, as the XML `EvtRender` gives them, newest first. Empty: no such channel,
/// no right to read it, or nothing matches.
pub fn query(channel: &str, xpath: &str, max: usize) -> Vec<String> {
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut out = Vec::new();
    unsafe {
        let q = EvtQuery(0, w(channel).as_ptr(), w(xpath).as_ptr(), EvtQueryChannelPath | EvtQueryReverseDirection);
        if q == 0 {
            return out;
        }
        let mut buf: Vec<u16> = vec![0; 8192];
        let mut left = max;
        while left > 0 {
            let mut evs = [0isize; BATCH];
            let mut n = 0u32;
            if EvtNext(q, evs.len().min(left) as u32, evs.as_mut_ptr(), 2000, 0, &mut n) == 0 {
                break; // ERROR_NO_MORE_ITEMS, or a timeout
            }
            for &e in &evs[..n as usize] {
                let (mut used, mut props) = (0u32, 0u32);
                let mut ok = EvtRender(0, e, EvtRenderEventXml, (buf.len() * 2) as u32, buf.as_mut_ptr().cast(), &mut used, &mut props) != 0;
                if !ok {
                    buf.resize(used as usize / 2 + 1, 0); // too small: grow once and render again
                    ok = EvtRender(0, e, EvtRenderEventXml, (buf.len() * 2) as u32, buf.as_mut_ptr().cast(), &mut used, &mut props) != 0;
                }
                if ok {
                    let len = (used as usize / 2).saturating_sub(1); // without the closing NUL
                    out.push(String::from_utf16_lossy(&buf[..len]));
                }
                EvtClose(e);
            }
            left -= n as usize;
        }
        EvtClose(q);
    }
    out
}

/// The newest boots' marks, oldest first: about twenty boots at three marks each. Empty when the channel cannot be read.
pub fn boot_marks() -> Vec<Event> {
    let mut v: Vec<Event> = query("System", BOOT_MARKS, 60).into_iter().filter_map(|x| parse(&x, "System")).collect();
    v.reverse();
    v
}

/// An opening tag: its attributes and, when it is not self-closing, what it holds.
struct Tag<'a> {
    attrs: &'a str,
    inner: &'a str,
    end: usize,
}

/// `<tag ...>` at or after `from`: what is between the name and `>`, and what the element holds.
fn tag<'a>(xml: &'a str, name: &str, from: usize) -> Option<Tag<'a>> {
    let open = xml.get(from..)?.find(&format!("<{name}"))? + from;
    let rest = xml.get(open + name.len() + 1..)?;
    // EvtRender quotes attributes with single quotes, the tests' XML with double ones: both are strings.
    let mut quote = None;
    let mut close = None;
    for (i, c) in rest.char_indices() {
        if quote.is_some_and(|q| q == c) {
            quote = None;
        } else if quote.is_none() && (c == '"' || c == '\'') {
            quote = Some(c);
        } else if c == '>' && quote.is_none() {
            close = Some(i);
            break;
        }
    }
    let close = close?;
    let attrs = &rest[..close];
    let body = open + name.len() + 1 + close + 1;
    if attrs.ends_with('/') {
        return Some(Tag { attrs: attrs.trim_end_matches('/'), inner: "", end: body });
    }
    let end = xml[body..].find(&format!("</{name}>"))? + body + name.len() + 3;
    Some(Tag { attrs, inner: &xml[body..end - name.len() - 3], end })
}

/// `Name="x"`, or `Name='x'` as EvtRender writes it, in a tag's attributes.
fn attr(attrs: &str, name: &str) -> Option<String> {
    let rest = &attrs[attrs.find(&format!("{name}="))? + name.len() + 1..];
    let q = rest.chars().next()?;
    (q == '"' || q == '\'').then(|| rest[1..].find(q).map(|e| decode(&rest[1..1 + e]))).flatten()
}

fn int(s: &str) -> Option<u32> {
    s.trim().parse().ok()
}

/// `2026-12-30T01:02:03.456Z` of the logs (UTC) as unix seconds.
pub fn unix(time: &str) -> Option<u64> {
    let n: Vec<u32> = time.trim_end_matches('Z').split(['-', 'T', ':']).map(|p| p.split('.').next().unwrap_or("").parse().ok()).collect::<Option<_>>()?;
    let &[y, mo, d, h, mi, s] = n.as_slice() else { return None };
    Some(days_from_civil(y as i64, mo as i64, d as i64)? as u64 * 86_400 + h as u64 * 3600 + mi as u64 * 60 + s as u64)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm); None for a day that does not exist.
fn days_from_civil(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else { break };
        let ent = &rest[1..end];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// One `<Event>` as `EvtRender` gives it (what `Get-WinEvent`'s `ToXml()` prints, with the rendered message).
pub fn parse(xml: &str, log: &'static str) -> Option<Event> {
    let system = tag(xml, "System", 0)?.inner;
    let provider = tag(system, "Provider", 0)?;
    let record = tag(system, "EventRecordID", 0)?.inner.trim().parse().ok()?;
    let t = tag(system, "TimeCreated", 0).and_then(|c| attr(c.attrs, "SystemTime")).and_then(|s| unix(&s))?;
    let id = tag(system, "EventID", 0).and_then(|c| int(c.inner))?;
    let level = tag(system, "Level", 0).and_then(|c| int(c.inner)).unwrap_or(0) as u8;
    let mut data = Vec::new();
    if let Some(e) = tag(xml, "EventData", 0) {
        let mut at = 0;
        while let Some(d) = tag(e.inner, "Data", at) {
            let name = attr(d.attrs, "Name").unwrap_or_else(|| data.len().to_string());
            data.push((name, decode(d.inner.trim())));
            at = d.end;
        }
    }
    let message = tag(xml, "RenderingInfo", 0).and_then(|r| tag(r.inner, "Message", 0)).map(|m| decode(m.inner).trim().to_string()).unwrap_or_default();
    Some(Event { log, record, t, provider: attr(provider.attrs, "Name")?, id, level, message, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRASH: &str = r#"<Event xmlns="http://schemas.microsoft.com/win/2004/08/events/event"><System><Provider Name="Application Error" /><EventID Qualifiers="0">1000</EventID><Level>2</Level><Task>100</Task><Keywords>0x80000000000000</Keywords><TimeCreated SystemTime="2026-12-30T01:02:03.456789Z" /><EventRecordID>45678</EventRecordID><Channel>Application</Channel><Computer>DESKTOP</Computer><Security UserID="S-1-5-18" /></System><EventData><Data Name="AppName">topbar.exe</Data><Data Name="AppVersion">0.17.2.0</Data><Data Name="ModuleName">ntdll.dll</Data><Data Name="ExceptionCode">c0000005</Data></EventData></Event>"#;
    const SERVICE: &str = "<Event><System><Provider Name=\"Service Control Manager\" Guid=\"{555908d1}\" EventSourceName=\"Service Control Manager\"/><EventID>7031</EventID><Version>0</Version><Level>2</Level><TimeCreated SystemTime=\"2026-01-31T23:59:59.000000Z\"/><EventRecordID>99</EventRecordID></System><EventData><Data Name=\"param1\">Foo &amp; Bar Service</Data><Data Name=\"param2\">unexpected</Data><Binary>...</Binary></EventData><RenderingInfo><Message>The Foo &amp; Bar Service service terminated unexpectedly. It has done this 1 time(s). The following corrective action will be taken in 60000 milliseconds: Restart the service.</Message><Level>Error</Level></RenderingInfo></Event>";

    #[test]
    fn a_crash_event_reads_its_fields_and_values() {
        let e = parse(CRASH, "Application").unwrap();
        assert_eq!((e.provider.as_str(), e.id, e.level, e.record), ("Application Error", 1000, 2, 45678));
        assert_eq!(Some(e.t), unix("2026-12-30T01:02:03Z"));
        assert_eq!(e.data[0], ("AppName".into(), "topbar.exe".into()));
        assert_eq!(e.data[3].1, "c0000005");
        assert!(e.message.is_empty());
        assert_eq!(e.data_line(100), "AppName=topbar.exe, AppVersion=0.17.2.0, ModuleName=ntdll.dll, ExceptionCode=c0000005");
        assert_eq!(e.data_line(20), "AppName=topbar.exe, ");
    }

    #[test]
    fn a_service_event_has_its_rendered_message() {
        let e = parse(SERVICE, "System").unwrap();
        assert_eq!(e.provider, "Service Control Manager");
        assert!(e.message.starts_with("The Foo & Bar Service service terminated"), "{}", e.message);
        assert_eq!(e.data[0].1, "Foo & Bar Service");
        assert_eq!(e.t % 86400, 86_399, "one second before midnight");
    }

    #[test]
    fn times_and_entities() {
        assert_eq!(unix("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(unix("2026-12-30T09:10:11.5Z"), Some(1_798_621_811));
        assert_eq!(unix("garbage"), None);
        assert_eq!(unix("2026-13-01T00:00:00Z"), None);
        assert_eq!(decode("a &lt;b&gt; &quot;c&quot; &apos;d&apos; &amp; &#65; &#x42; &nope; &"), "a <b> \"c\" 'd' & A B &nope; &");
        assert_eq!(tag("<A x=\"1\"><B>in</B></A>", "B", 0).unwrap().inner, "in");
        assert_eq!(tag("<A x=\"1\"/><B>in</B>", "A", 0).unwrap().inner, "");
        assert_eq!(tag("<A x=\"a&gt;b\">t</A>", "A", 0).unwrap().attrs, " x=\"a&gt;b\"");
    }

    #[test]
    fn the_boot_marks_are_readable() {
        let marks = boot_marks();
        assert!(marks.windows(2).all(|w| w[0].t <= w[1].t), "oldest first");
        let kinds = crate::boots::assemble(&marks);
        if let Some(last) = kinds.last() {
            eprintln!("last boot: {} {:?} s", last.kind.name(), last.secs);
        }
    }

    #[test]
    fn the_system_log_answers() {
        let newest = query("System", "*", 1);
        assert_eq!(newest.len(), 1, "the System channel is readable without administrator rights");
        assert!(parse(&newest[0], "System").is_some());
        assert!(query("No-Such-Channel-xyz", "*", 1).is_empty());
    }

    #[test]
    fn a_tail_seeded_from_now_reports_only_what_comes_after() {
        let mut t = Tail::from_start();
        let all = t.pull();
        let again = t.pull();
        assert!(again.is_empty(), "nothing new in the same second: {}", again.len());
        let mut fresh = Tail::from_now();
        assert!(fresh.pull().is_empty());
        assert!(all.iter().all(|e| e.level <= 2 && LOGS.contains(&e.log)));
    }
}
