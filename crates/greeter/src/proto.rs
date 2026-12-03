//! What LightDM and its greeters say to each other: messages of an id, a length
//! and fields; numbers are big-endian, texts carry their length.

/// PAM's kinds of messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Something that isn't shown while typed.
    Secret,
    /// Something that is.
    Question,
    Error,
    Info,
}

impl Style {
    fn read(n: u32) -> Style {
        match n {
            1 => Style::Secret,
            2 => Style::Question,
            3 => Style::Error,
            _ => Style::Info,
        }
    }

    pub fn wants_answer(self) -> bool {
        matches!(self, Style::Secret | Style::Question)
    }
}

#[derive(Debug, PartialEq)]
pub enum FromServer {
    Connected,
    Prompt { seq: u32, messages: Vec<(Style, String)> },
    /// PAM's result; 0 is success.
    End { seq: u32, result: u32 },
    /// 0: it starts.
    Session { result: u32 },
    Reset,
    Other,
}

pub enum ToServer<'a> {
    Connect,
    Authenticate { seq: u32, user: &'a str },
    Answer(&'a [String]),
    Cancel,
    /// Empty: the default one.
    Start(&'a str),
}

fn number(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_be_bytes());
}

fn text(out: &mut Vec<u8>, s: &str) {
    number(out, s.len() as u32);
    out.extend(s.as_bytes());
}

impl ToServer<'_> {
    pub fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        let id = match self {
            ToServer::Connect => {
                text(&mut b, env!("CARGO_PKG_VERSION"));
                number(&mut b, 0); // not resettable: one greeter per login
                number(&mut b, 1); // the version of this conversation
                0
            }
            ToServer::Authenticate { seq, user } => {
                number(&mut b, *seq);
                text(&mut b, user);
                1
            }
            ToServer::Answer(all) => {
                number(&mut b, all.len() as u32);
                all.iter().for_each(|a| text(&mut b, a));
                3
            }
            ToServer::Start(session) => {
                text(&mut b, session);
                4
            }
            ToServer::Cancel => 5,
        };
        let mut out = Vec::new();
        number(&mut out, id);
        number(&mut out, b.len() as u32);
        out.append(&mut b);
        out
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self) -> Option<u32> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*n))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.number()? as usize;
        let (s, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(s).into_owned())
    }
}

/// The id and the length of what follows.
pub fn header(b: &[u8; 8]) -> (u32, usize) {
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (n(0), n(4) as usize)
}

pub fn read(id: u32, payload: &[u8]) -> Option<FromServer> {
    let mut r = Reader(payload);
    Some(match id {
        0 | 7 => FromServer::Connected,
        1 => {
            let seq = r.number()?;
            r.text()?;
            let n = r.number()?;
            let mut messages = Vec::new();
            for _ in 0..n {
                messages.push((Style::read(r.number()?), r.text()?));
            }
            FromServer::Prompt { seq, messages }
        }
        2 => {
            let seq = r.number()?;
            r.text()?;
            FromServer::End { seq, result: r.number()? }
        }
        3 => FromServer::Session { result: r.number()? },
        6 => FromServer::Reset,
        _ => FromServer::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sending() {
        assert_eq!(
            ToServer::Authenticate { seq: 3, user: "me" }.bytes(),
            [0, 0, 0, 1, 0, 0, 0, 10, 0, 0, 0, 3, 0, 0, 0, 2, b'm', b'e']
        );
        assert_eq!(
            ToServer::Answer(&["pw".into()]).bytes(),
            [0, 0, 0, 3, 0, 0, 0, 10, 0, 0, 0, 1, 0, 0, 0, 2, b'p', b'w']
        );
        assert_eq!(ToServer::Cancel.bytes(), [0, 0, 0, 5, 0, 0, 0, 0]);
        assert_eq!(ToServer::Start("").bytes(), [0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 0]);
        let c = ToServer::Connect.bytes();
        assert_eq!(c.len(), 8 + header(c[..8].try_into().unwrap()).1);
    }

    #[test]
    fn receiving() {
        let mut b = Vec::new();
        number(&mut b, 4);
        text(&mut b, "me");
        number(&mut b, 2);
        number(&mut b, 4);
        text(&mut b, "Hello");
        number(&mut b, 1);
        text(&mut b, "Password: ");
        let want = FromServer::Prompt { seq: 4, messages: vec![(Style::Info, "Hello".into()), (Style::Secret, "Password: ".into())] };
        assert_eq!(read(1, &b), Some(want));
        let mut b = Vec::new();
        number(&mut b, 4);
        text(&mut b, "me");
        number(&mut b, 7);
        assert_eq!(read(2, &b), Some(FromServer::End { seq: 4, result: 7 }));
        assert_eq!(read(3, &[0, 0, 0, 0]), Some(FromServer::Session { result: 0 }));
        // Cut off, or lying about its length.
        assert_eq!(read(1, &b), None);
        assert_eq!(read(2, &[0, 0, 0, 1, 255, 255, 255, 255]), None);
        assert_eq!(read(99, &[]), Some(FromServer::Other));
    }
}
