//! Logging in: what's typed, what LightDM is told, and what the screen says.

use crate::proto::{FromServer, Style, ToServer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Waiting for the password.
    Login,
    Checking,
    /// It's right.
    Welcome,
}

pub struct Login {
    pub users: Vec<String>,
    pub user: usize,
    pub typed: String,
    pub mode: Mode,
    /// Below the card, instead of the name.
    pub question: Option<String>,
    /// What's typed may be seen.
    pub visible: bool,
    pub message: Option<String>,
    pub wrong: bool,
    seq: u32,
    /// LightDM waits for this many answers.
    wanted: usize,
    /// The password was entered before LightDM asked.
    early: bool,
    /// PAM said something itself.
    told: bool,
    connected: bool,
    send: Box<dyn FnMut(Vec<u8>)>,
}

/// Overwritten before it's dropped.
pub fn wipe(s: &mut String) {
    // SAFETY: zeros are valid UTF-8.
    unsafe { s.as_bytes_mut() }.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
    s.clear();
}

impl Login {
    pub fn new(users: Vec<String>, user: usize, send: impl FnMut(Vec<u8>) + 'static) -> Login {
        let mut l = Login {
            user: user.min(users.len().saturating_sub(1)),
            users,
            typed: String::new(),
            mode: Mode::Login,
            question: None,
            visible: false,
            message: None,
            wrong: false,
            seq: 0,
            wanted: 0,
            early: false,
            told: false,
            connected: false,
            send: Box::new(send),
        };
        l.tell(ToServer::Connect);
        l
    }

    pub fn name(&self) -> &str {
        self.users.get(self.user).map_or("", String::as_str)
    }

    /// Which try this is.
    pub fn seq(&self) -> u32 {
        self.seq
    }

    fn tell(&mut self, m: ToServer) {
        let mut b = m.bytes();
        (self.send)(b.clone());
        b.fill(0);
    }

    fn begin(&mut self) {
        if !self.connected || self.users.is_empty() {
            return;
        }
        self.seq += 1;
        self.wanted = 0;
        self.told = false;
        self.question = None;
        self.visible = false;
        let name = self.name().to_owned();
        self.tell(ToServer::Authenticate { seq: self.seq, user: &name });
    }

    // ───────────── Keys ─────────────

    pub fn push(&mut self, s: &str) {
        if self.mode == Mode::Login && self.typed.len() + s.len() <= 512 && !s.chars().any(char::is_control) {
            // Grows in place, so no copies are left behind.
            if self.typed.capacity() < 512 {
                self.typed.reserve(512 - self.typed.len());
            }
            self.typed.push_str(s);
            self.wrong = false;
        }
    }

    pub fn back(&mut self) {
        if self.mode == Mode::Login {
            self.typed.pop();
        }
    }

    pub fn clear(&mut self) {
        if self.mode == Mode::Login {
            wipe(&mut self.typed);
        }
    }

    /// The next or the previous user.
    pub fn turn(&mut self, by: isize) {
        if self.mode != Mode::Login || self.users.len() < 2 {
            return;
        }
        let n = self.users.len() as isize;
        self.user = (self.user as isize + by).rem_euclid(n) as usize;
        wipe(&mut self.typed);
        self.message = None;
        self.wrong = false;
        self.early = false;
        self.tell(ToServer::Cancel);
        self.begin();
    }

    /// Enter. An empty password isn't sent: it would count as a failed try.
    pub fn submit(&mut self) {
        if self.mode != Mode::Login || self.typed.is_empty() || !self.connected {
            return;
        }
        self.mode = Mode::Checking;
        self.message = None;
        self.wrong = false;
        if self.wanted == 0 {
            self.early = true;
        } else {
            self.answer();
        }
    }

    fn answer(&mut self) {
        self.early = false;
        // One field: the first question gets it, any others nothing.
        let mut all = vec![String::new(); self.wanted];
        if let Some(a) = all.first_mut() {
            *a = std::mem::take(&mut self.typed);
        }
        self.wanted = 0;
        self.tell(ToServer::Answer(&all));
        all.iter_mut().for_each(wipe);
    }

    // ───────────── LightDM ─────────────

    /// True: the password is right; start the session when the screen is ready.
    pub fn hear(&mut self, m: FromServer) -> bool {
        match m {
            FromServer::Connected => {
                self.connected = true;
                self.begin();
            }
            FromServer::Prompt { seq, messages } if seq == self.seq => {
                for (style, text) in &messages {
                    if matches!(style, Style::Error | Style::Info) && !text.trim().is_empty() {
                        self.message = Some(text.trim().to_owned());
                        self.told = true;
                    }
                }
                let asked: Vec<_> = messages.iter().filter(|(s, _)| s.wants_answer()).collect();
                self.wanted = asked.len();
                if let Some((style, text)) = asked.first() {
                    self.visible = *style == Style::Question;
                    let text = text.trim().trim_end_matches(':');
                    // "Password" goes without saying.
                    let plain = text.is_empty() || text.eq_ignore_ascii_case("password");
                    self.question = (!plain).then(|| text.to_owned());
                    if self.early {
                        self.answer();
                    } else {
                        self.mode = Mode::Login;
                    }
                }
            }
            FromServer::End { seq, result } if seq == self.seq => {
                if result == 0 {
                    self.mode = Mode::Welcome;
                    self.message = None;
                    return true;
                }
                self.again("That password doesn't work.");
            }
            FromServer::Session { result } if result != 0 => {
                self.told = false;
                self.again("The session didn't start.");
            }
            FromServer::Reset => self.begin(),
            _ => {}
        }
        false
    }

    fn again(&mut self, why: &str) {
        // What PAM said is more precise ("the account is locked …").
        if !self.told {
            self.message = Some(why.to_owned());
        }
        self.wrong = true;
        self.early = false;
        self.mode = Mode::Login;
        wipe(&mut self.typed);
        self.begin();
    }

    pub fn start(&mut self) {
        self.tell(ToServer::Start(""));
    }
}

/// People who can log in: name by name, as in the password file.
pub fn users(passwd: &str) -> Vec<String> {
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let shell = f.get(6).copied().unwrap_or("");
            let person = (1000..60_000).contains(&uid) && !shell.ends_with("nologin") && !shell.ends_with("false");
            person.then(|| f[0].to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Sent = Rc<RefCell<Vec<Vec<u8>>>>;

    fn login(users: &[&str]) -> (Login, Sent) {
        let sent: Sent = Rc::default();
        let s = sent.clone();
        let mut l = Login::new(users.iter().map(|u| u.to_string()).collect(), 0, move |b| s.borrow_mut().push(b));
        assert_eq!(sent.borrow()[0][..4], [0, 0, 0, 0]);
        l.hear(FromServer::Connected);
        (l, sent)
    }

    fn prompt(seq: u32) -> FromServer {
        FromServer::Prompt { seq, messages: vec![(Style::Secret, "Password: ".into())] }
    }

    fn last(sent: &Sent) -> Vec<u8> {
        sent.borrow().last().unwrap().clone()
    }

    #[test]
    fn right() {
        let (mut l, sent) = login(&["me"]);
        assert_eq!(last(&sent), ToServer::Authenticate { seq: 1, user: "me" }.bytes());
        l.hear(prompt(1));
        assert_eq!((l.mode, &l.question, l.visible), (Mode::Login, &None, false));
        l.submit();
        assert_eq!(l.mode, Mode::Login, "nothing typed, nothing sent");
        l.push("pa");
        l.push("\u{8}");
        l.push("px");
        l.back();
        l.submit();
        assert_eq!((last(&sent), l.mode), (ToServer::Answer(&["pap".into()]).bytes(), Mode::Checking));
        assert!(l.typed.is_empty());
        l.push("more");
        assert!(l.typed.is_empty(), "nothing while it's being checked");
        assert!(l.hear(FromServer::End { seq: 1, result: 0 }));
        assert_eq!(l.mode, Mode::Welcome);
        l.start();
        assert_eq!(last(&sent), ToServer::Start("").bytes());
    }

    #[test]
    fn wrong_and_locked() {
        let (mut l, sent) = login(&["me"]);
        l.hear(prompt(1));
        l.push("x");
        l.submit();
        assert!(!l.hear(FromServer::End { seq: 1, result: 7 }));
        assert_eq!((l.message.as_deref(), l.wrong, l.mode), (Some("That password doesn't work."), true, Mode::Login));
        assert_eq!(last(&sent), ToServer::Authenticate { seq: 2, user: "me" }.bytes());
        // A late word about the first try changes nothing.
        l.hear(FromServer::End { seq: 1, result: 0 });
        assert_eq!(l.mode, Mode::Login);
        l.hear(FromServer::Prompt {
            seq: 2,
            messages: vec![(Style::Info, "The account is locked.".into()), (Style::Secret, "Password:".into())],
        });
        l.push("y");
        assert!(!l.wrong);
        l.submit();
        // Said before the try, still true after it.
        l.hear(FromServer::Prompt { seq: 2, messages: vec![(Style::Error, "(9 minutes left to unlock)".into())] });
        l.hear(FromServer::End { seq: 2, result: 7 });
        assert_eq!(l.message.as_deref(), Some("(9 minutes left to unlock)"));
    }

    #[test]
    fn faster_than_lightdm() {
        let (mut l, sent) = login(&["me"]);
        l.push("quick");
        l.submit();
        assert_eq!(l.mode, Mode::Checking);
        l.hear(prompt(1));
        assert_eq!(last(&sent), ToServer::Answer(&["quick".into()]).bytes());
        assert_eq!(l.mode, Mode::Checking);
    }

    #[test]
    fn questions() {
        let (mut l, sent) = login(&["me"]);
        l.hear(prompt(1));
        l.push("pw");
        l.submit();
        l.hear(FromServer::Prompt { seq: 1, messages: vec![(Style::Question, "One-time code:".into())] });
        assert_eq!((l.question.as_deref(), l.visible, l.mode), (Some("One-time code"), true, Mode::Login));
        l.push("123");
        l.submit();
        assert_eq!(last(&sent), ToServer::Answer(&["123".into()]).bytes());
    }

    #[test]
    fn several_users() {
        let (mut l, sent) = login(&["me", "you"]);
        l.hear(prompt(1));
        l.push("abc");
        l.turn(-1);
        assert_eq!((l.name(), l.typed.as_str()), ("you", ""));
        let n = sent.borrow().len();
        assert_eq!(sent.borrow()[n - 2], ToServer::Cancel.bytes());
        assert_eq!(last(&sent), ToServer::Authenticate { seq: 2, user: "you" }.bytes());
        // The answer to the cancelled one.
        l.hear(FromServer::End { seq: 1, result: 19 });
        assert_eq!((l.message.as_deref(), l.wrong), (None, false));
        let (mut one, _) = login(&["me"]);
        one.turn(1);
        assert_eq!(one.name(), "me");
    }

    #[test]
    fn no_session() {
        let (mut l, _) = login(&["me"]);
        l.hear(prompt(1));
        l.push("pw");
        l.submit();
        l.hear(FromServer::End { seq: 1, result: 0 });
        l.hear(FromServer::Session { result: 1 });
        assert_eq!((l.mode, l.message.as_deref()), (Mode::Login, Some("The session didn't start.")));
    }

    #[test]
    fn people() {
        let p = "root:x:0:0::/root:/bin/bash\nme:x:1000:1000::/home/me:/usr/bin/zsh\nsvc:x:1001:1::/:/usr/bin/nologin\nnobody:x:65534:1::/:/usr/bin/zsh\nodd\n";
        assert_eq!(users(p), ["me"]);
        let mut s = String::from("secret");
        wipe(&mut s);
        assert!(s.is_empty());
    }
}
