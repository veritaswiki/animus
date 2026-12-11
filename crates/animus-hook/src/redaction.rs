use serde_json::Value;

const REDACTED_SECRET: &str = "[REDACTED_SECRET]";
const REDACTED_PII: &str = "[REDACTED_PII]";
const REDACTED_PRIVATE_IP: &str = "[REDACTED_PRIVATE_IP]";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RedactionReport {
    pub redacted: bool,
    pub secret_hits: usize,
    pub pii_hits: usize,
    pub private_ip_hits: usize,
}

impl RedactionReport {
    pub fn merge(&mut self, o: Self) {
        self.redacted |= o.redacted;
        self.secret_hits = self.secret_hits.saturating_add(o.secret_hits);
        self.pii_hits = self.pii_hits.saturating_add(o.pii_hits);
        self.private_ip_hits = self.private_ip_hits.saturating_add(o.private_ip_hits);
    }

    pub fn total_hits(&self) -> usize {
        self.secret_hits
            .saturating_add(self.pii_hits)
            .saturating_add(self.private_ip_hits)
    }
}

pub fn redact_text(input: &str) -> (String, RedactionReport) {
    let b = input.as_bytes();
    let (mut rep, mut out, mut last, mut i) = (RedactionReport::default(), String::new(), 0, 0);
    while i < b.len() {
        let hit = match_secret(b, i)
            .map(|e| (e, REDACTED_SECRET, 0u8))
            .or_else(|| match_pii(b, i).map(|e| (e, REDACTED_PII, 1u8)))
            .or_else(|| match_private_ip(b, i).map(|e| (e, REDACTED_PRIVATE_IP, 2u8)));
        let Some((end, tag, kind)) = hit else {
            i += 1;
            continue;
        };
        if !rep.redacted {
            out.reserve(input.len());
            rep.redacted = true;
        }
        if let Some(s) = input.get(last..i) {
            out.push_str(s);
        }
        out.push_str(tag);
        match kind {
            0 => rep.secret_hits = rep.secret_hits.saturating_add(1),
            1 => rep.pii_hits = rep.pii_hits.saturating_add(1),
            _ => rep.private_ip_hits = rep.private_ip_hits.saturating_add(1),
        }
        last = end;
        i = end;
    }
    if !rep.redacted {
        return (input.to_owned(), rep);
    }
    if let Some(tail) = input.get(last..) {
        out.push_str(tail);
    }
    (out, rep)
}

pub fn redact_json_value(value: &mut Value) -> RedactionReport {
    let mut rep = RedactionReport::default();
    match value {
        Value::String(s) => {
            let (clean, r) = redact_text(s);
            if r.redacted {
                *s = clean;
                rep.merge(r);
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|v| rep.merge(redact_json_value(v))),
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_secret_key(k) {
                    if let Value::String(s) = v {
                        if !s.is_empty() && s != REDACTED_SECRET {
                            *s = REDACTED_SECRET.to_owned();
                            rep.redacted = true;
                            rep.secret_hits = rep.secret_hits.saturating_add(1);
                        }
                        continue;
                    }
                }
                rep.merge(redact_json_value(v));
            }
        }
        _ => {}
    }
    rep
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn is_tok(c: u8) -> bool {
    is_word(c) || c == b'-'
}

fn is_bound(b: &[u8], idx: usize) -> bool {
    !b.get(idx).is_some_and(|&c| is_tok(c))
}

fn scan(b: &[u8], mut i: usize, cap: usize, f: fn(u8) -> bool) -> usize {
    let end = i.saturating_add(cap).min(b.len());
    while i < end && b.get(i).is_some_and(|&c| f(c)) {
        i += 1;
    }
    i
}

fn match_pat(b: &[u8], i: usize, pat: &[u8]) -> Option<usize> {
    let end = i + pat.len();
    if (i > 0 && !is_bound(b, i - 1)) || !is_bound(b, end) {
        return None;
    }
    let sl = b.get(i..end)?;
    sl.iter()
        .zip(pat)
        .all(|(&c, &p)| {
            if p == b'#' {
                c.is_ascii_digit()
            } else {
                c == p
            }
        })
        .then_some(end)
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn is_secret_key(k: &str) -> bool {
    const KEYS: [&str; 11] = [
        "api_key",
        "apikey",
        "secret",
        "secret_key",
        "access_token",
        "refresh_token",
        "password",
        "passwd",
        "private_key",
        "authorization",
        "token",
    ];
    KEYS.iter().any(|key| k.eq_ignore_ascii_case(key))
}

fn match_secret(b: &[u8], i: usize) -> Option<usize> {
    match *b.get(i)? {
        b'-' => match_pem(b, i),
        b'b' | b'B' => match_bearer(b, i),
        b'e' => match_jwt(b, i),
        b's' | b'A' | b'g' | b'x' => match_prefix(b, i),
        _ => None,
    }
}

fn match_pem(b: &[u8], i: usize) -> Option<usize> {
    let hdr = b.get(i..)?.strip_prefix(b"-----BEGIN ")?;
    let win = hdr.get(..69.min(hdr.len()))?;
    let rel = find_sub(win, b"PRIVATE KEY-----")?;
    if win.get(..rel)?.contains(&b'\n') {
        return None;
    }
    let mut pos = i + 27 + rel;
    while let Some(r) = find_sub(b.get(pos..)?, b"-----END ") {
        let eh = pos + r + 9;
        let tail = b.get(eh..(eh + 64).min(b.len()))?;
        if let Some(k) = find_sub(tail, b"PRIVATE KEY-----")
            .filter(|&k| !tail.get(..k).is_some_and(|t| t.contains(&b'\n')))
        {
            return Some(eh + k + 16);
        }
        pos = eh;
    }
    None
}

fn match_bearer(b: &[u8], i: usize) -> Option<usize> {
    if (i > 0 && b.get(i - 1).is_some_and(|&c| is_word(c)))
        || !b.get(i..i + 7)?.eq_ignore_ascii_case(b"bearer ")
    {
        return None;
    }
    let end = scan(b, i + 7, 512, |c| {
        c.is_ascii_alphanumeric() || b"._~+/-=".contains(&c)
    });
    (end - (i + 7) >= 12).then_some(end)
}

fn match_prefix(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && b.get(i - 1).is_some_and(|&c| is_tok(c)) {
        return None;
    }
    let rest = b.get(i..)?;
    if rest.starts_with(b"AKIA") {
        let seg = b.get(i + 4..i + 20)?;
        let ok = seg
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        return (ok && !b.get(i + 20).is_some_and(|&c| is_word(c))).then_some(i + 20);
    }
    const PFX: [&[u8]; 13] = [
        b"sk-ant-",
        b"sk-proj-",
        b"sk-",
        b"AIza",
        b"github_pat_",
        b"ghp_",
        b"gho_",
        b"ghu_",
        b"ghs_",
        b"xoxb-",
        b"xoxp-",
        b"xoxa-",
        b"xoxr-",
    ];
    let p = PFX.iter().copied().find(|p| rest.starts_with(p))?;
    let min_len = if p == b"AIza" { 20 } else { 16 };
    let end = scan(b, i + p.len(), 256, is_tok);
    (end - (i + p.len()) >= min_len).then_some(end)
}

fn match_jwt(b: &[u8], i: usize) -> Option<usize> {
    if (i > 0 && b.get(i - 1).is_some_and(|&c| is_word(c))) || !b.get(i..)?.starts_with(b"eyJ") {
        return None;
    }
    let p = scan(b, i + 3, 256, is_tok);
    if p == i + 3 || b.get(p) != Some(&b'.') || !b.get(p + 1..)?.starts_with(b"eyJ") {
        return None;
    }
    let q = scan(b, p + 4, 256, is_tok);
    if q == p + 4 || b.get(q) != Some(&b'.') {
        return None;
    }
    let r = scan(b, q + 1, 256, |c| is_tok(c) || c == b'=');
    (r > q + 1 && r - i >= 30).then_some(r)
}

fn match_pii(b: &[u8], i: usize) -> Option<usize> {
    let ch = *b.get(i)?;
    if ch.is_ascii_alphanumeric() {
        if let Some(e) = match_email(b, i) {
            return Some(e);
        }
    }
    if ch.is_ascii_digit() {
        if let Some(e) =
            match_pat(b, i, b"###-##-####").or_else(|| match_pat(b, i, b"###-###-####"))
        {
            return Some(e);
        }
    }
    match ch {
        b'(' => match_pat(b, i, b"(###) ###-####"),
        b'+' => match_intl_phone(b, i),
        _ => None,
    }
}

fn match_email(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && b.get(i - 1).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    let p = scan(b, i, 64, |c| {
        c.is_ascii_alphanumeric() || b"._%+-".contains(&c)
    });
    if p == i || b.get(p) != Some(&b'@') || b.get(p - 1) == Some(&b'.') {
        return None;
    }
    let d = p + 1;
    let mut q = scan(b, d, 128, |c| {
        c.is_ascii_alphanumeric() || c == b'.' || c == b'-'
    });
    while q > d && b.get(q - 1).is_some_and(|&c| c == b'.' || c == b'-') {
        q -= 1;
    }
    let dom = b.get(d..q)?;
    if dom.is_empty()
        || matches!(dom.first(), Some(b'.' | b'-'))
        || b.get(q).is_some_and(u8::is_ascii_alphanumeric)
        || dom.windows(2).any(|w| w == b"..")
    {
        return None;
    }
    let tld = dom.get(dom.iter().rposition(|&c| c == b'.')? + 1..)?;
    ((2..=12).contains(&tld.len()) && tld.iter().all(u8::is_ascii_alphabetic)).then_some(q)
}

fn match_intl_phone(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && !is_bound(b, i - 1) {
        return None;
    }
    let p0 = scan(b, i + 1, 3, |c| c.is_ascii_digit());
    let sep0 = *b.get(p0)?;
    if p0 == i + 1 || !b" -.(".contains(&sep0) {
        return None;
    }
    let (mut p, mut dg, mut sp, mut end) = (p0, 0usize, 0usize, p0);
    while p - i < 24 {
        match b.get(p) {
            Some(&c) if c.is_ascii_digit() => {
                dg += 1;
                end = p + 1;
            }
            Some(&c) if b" -.()".contains(&c) => sp += 1,
            _ => break,
        }
        p += 1;
    }
    ((7..=12).contains(&dg) && !(sp == 1 && sep0 == b'.') && is_bound(b, end)).then_some(end)
}

fn match_private_ip(b: &[u8], i: usize) -> Option<usize> {
    let is_ip = |&c: &u8| c.is_ascii_digit() || c == b'.';
    if i > 0 && b.get(i - 1).is_some_and(is_ip) {
        return None;
    }
    let (mut oct, mut p) = ([0u8; 4], i);
    for (idx, slot) in oct.iter_mut().enumerate() {
        if idx > 0 {
            if b.get(p) != Some(&b'.') {
                return None;
            }
            p += 1;
        }
        let (s, mut v) = (p, 0u16);
        while p - s < 3 && b.get(p).is_some_and(u8::is_ascii_digit) {
            v = v * 10 + u16::from(b.get(p).copied().unwrap_or(b'0') - b'0');
            p += 1;
        }
        if p == s || v > 255 {
            return None;
        }
        *slot = v as u8;
    }
    if b.get(p).is_some_and(is_ip) {
        return None;
    }
    let ok = oct[0] == 10
        || (oct[0] == 100 && (64..=127).contains(&oct[1]))
        || (oct[0] == 172 && (16..=31).contains(&oct[1]))
        || (oct[0] == 192 && oct[1] == 168)
        || (oct[0] == 169 && oct[1] == 254);
    ok.then_some(p)
}
