//! Polkit authentication agent: the password prompt apps get when they need
//! admin rights (pkexec, disk tools, systemd units from GUIs, …).
//!
//! How it works:
//!   * We export `org.freedesktop.PolicyKit1.AuthenticationAgent` on the system
//!     bus and register it for our login session with polkitd.
//!   * polkitd calls `BeginAuthentication` with a cookie. We show the prompt and
//!     run polkit's own `polkit-agent-helper-1` (via its systemd socket, or the
//!     setuid binary on older systems). The helper does PAM and reports the
//!     result straight to polkitd — papershell only relays what the user types
//!     and never stores or logs it.
//!   * The method call is answered when the helper says SUCCESS, or with
//!     `org.freedesktop.PolicyKit1.Error.Cancelled` if the user cancels.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};

use crate::x11::{self, Rect};

const AGENT_PATH: &str = "/org/papershell/PolicyKit1/AuthenticationAgent";
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";
const HELPER_BIN: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";
const WIDTH: i32 = 480;
const CANCELLED: &str = "org.freedesktop.PolicyKit1.Error.Cancelled";

const XML: &str = r#"
<node>
  <interface name="org.freedesktop.PolicyKit1.AuthenticationAgent">
    <method name="BeginAuthentication">
      <arg type="s" name="action_id" direction="in"/>
      <arg type="s" name="message" direction="in"/>
      <arg type="s" name="icon_name" direction="in"/>
      <arg type="a{ss}" name="details" direction="in"/>
      <arg type="s" name="cookie" direction="in"/>
      <arg type="a(sa{sv})" name="identities" direction="in"/>
    </method>
    <method name="CancelAuthentication">
      <arg type="s" name="cookie" direction="in"/>
    </method>
  </interface>
</node>"#;

/// One BeginAuthentication call from polkitd.
struct Request {
    cookie: String,
    action_id: String,
    message: String,
    details: HashMap<String, String>,
    /// Users that may authenticate, best choice first.
    users: Vec<String>,
    invocation: gio::DBusMethodInvocation,
}

/// The request on screen and its helper connection.
///
/// The helper only starts when the user submits: every PAM conversation that
/// ends without a correct answer (even a cancel) counts as a failed login for
/// pam_faillock, and three of those lock the account.
struct Active {
    req: Request,
    user: String,
    /// Helper's stdin while a check is running.
    out: Option<gio::OutputStream>,
    /// Keeps the helper connection / process alive.
    _keep: Option<glib::Object>,
    /// What the user typed, sent at the helper's first prompt.
    pending: Option<Vec<u8>>,
    /// The helper asked a follow-up question and waits for the entry.
    awaiting: bool,
    /// PAM explained a failure itself (e.g. account locked) this run.
    pam_said: bool,
}

struct Ui {
    window: gtk::Window,
    message: gtk::Label,
    details: gtk::Grid,
    user: gtk::Label,
    users: gtk::DropDown,
    prompt: gtk::Label,
    entry: gtk::Entry,
    status: gtk::Label,
    ok: gtk::Button,
    cancel: gtk::Button,
}

pub struct Agent {
    ui: Ui,
    queue: RefCell<VecDeque<Request>>,
    active: RefCell<Option<Active>>,
    /// Bumped for every helper run; stale readers check it and stop.
    epoch: Cell<u64>,
    pos: Cell<(i32, i32)>,
    /// We hold the keyboard while the prompt is open (see `present`).
    grabbed: Cell<bool>,
    monitor: Box<dyn Fn() -> Option<Rect>>,
    _registration: RefCell<Option<(gio::DBusConnection, gio::RegistrationId)>>,
}

impl Agent {
    /// Create the prompt and register with polkitd. `monitor` says where to show it.
    pub fn start(app: &gtk::Application, monitor: impl Fn() -> Option<Rect> + 'static) -> Rc<Self> {
        let agent = Rc::new(Agent {
            ui: build_ui(app),
            queue: RefCell::default(),
            active: RefCell::default(),
            epoch: Cell::new(0),
            pos: Cell::new((0, 0)),
            grabbed: Cell::new(false),
            monitor: Box::new(monitor),
            _registration: RefCell::default(),
        });
        agent.connect_ui();
        let weak = Rc::downgrade(&agent);
        glib::spawn_future_local(async move {
            let Some(a) = weak.upgrade() else { return };
            if let Err(e) = a.register().await {
                eprintln!("papershell: polkit agent not registered: {e}");
            }
        });
        agent
    }

    // ───────────── D-Bus ─────────────

    async fn register(self: &Rc<Self>) -> Result<(), glib::Error> {
        let conn = gio::bus_get_future(gio::BusType::System).await?;
        let node = gio::DBusNodeInfo::for_xml(XML)?;
        let iface = node.lookup_interface("org.freedesktop.PolicyKit1.AuthenticationAgent").expect("interface");
        let weak = Rc::downgrade(self);
        let id = conn
            .register_object(AGENT_PATH, &iface)
            .method_call(move |_, _, _, _, method, params, inv| {
                let Some(a) = weak.upgrade() else {
                    inv.return_dbus_error(CANCELLED, "agent gone");
                    return;
                };
                match method {
                    "BeginAuthentication" => a.begin(&params, inv),
                    "CancelAuthentication" => {
                        let cookie: String = params.child_value(0).get().unwrap_or_default();
                        a.cancel_cookie(&cookie);
                        inv.return_value(None);
                    }
                    _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
                }
            })
            .build()?;
        *self._registration.borrow_mut() = Some((conn.clone(), id));

        let args = glib::Variant::tuple_from_iter([
            subject(),
            std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".into()).to_variant(),
            AGENT_PATH.to_variant(),
        ]);
        // After a hot reload polkitd may not have noticed the old process is
        // gone yet ("agent already exists") — retry for a few seconds.
        let mut last = None;
        for _ in 0..12 {
            match conn
                .call_future(
                    Some("org.freedesktop.PolicyKit1"),
                    "/org/freedesktop/PolicyKit1/Authority",
                    "org.freedesktop.PolicyKit1.Authority",
                    "RegisterAuthenticationAgent",
                    Some(&args),
                    None,
                    gio::DBusCallFlags::NONE,
                    5000,
                )
                .await
            {
                Ok(_) => {
                    eprintln!("papershell: polkit agent registered");
                    return Ok(());
                }
                Err(e) => last = Some(e),
            }
            glib::timeout_future(Duration::from_millis(500)).await;
        }
        Err(last.expect("tried"))
    }

    fn begin(self: &Rc<Self>, p: &glib::Variant, inv: gio::DBusMethodInvocation) {
        let s = |i: usize| p.child_value(i).get::<String>().unwrap_or_default();
        let details: HashMap<String, String> = p.child_value(3).get().unwrap_or_default();
        let users = candidates(&p.child_value(5));
        if users.is_empty() {
            inv.return_dbus_error(CANCELLED, "no user to authenticate as");
            return;
        }
        let req = Request { action_id: s(0), message: s(1), details, cookie: s(4), users, invocation: inv };
        if self.active.borrow().is_some() {
            self.queue.borrow_mut().push_back(req);
        } else {
            self.show(req);
        }
    }

    /// polkitd withdrew a request (the app quit, timeout, …).
    fn cancel_cookie(self: &Rc<Self>, cookie: &str) {
        let mut q = self.queue.borrow_mut();
        if let Some(i) = q.iter().position(|r| r.cookie == cookie) {
            if let Some(r) = q.remove(i) {
                r.invocation.return_dbus_error(CANCELLED, "cancelled");
            }
            return;
        }
        drop(q);
        let is_active = self.active.borrow().as_ref().is_some_and(|a| a.req.cookie == cookie);
        if is_active {
            self.finish(false);
        }
    }

    // ───────────── Flow ─────────────

    fn show(self: &Rc<Self>, req: Request) {
        let ui = &self.ui;
        ui.message.set_text(&req.message);
        fill_details(&ui.details, &req);
        let user = req.users[0].clone();
        let many = req.users.len() > 1;
        ui.user.set_visible(!many);
        ui.users.set_visible(many);
        ui.user.set_text(&user);
        if many {
            let names: Vec<&str> = req.users.iter().map(String::as_str).collect();
            ui.users.set_model(Some(&gtk::StringList::new(&names)));
            ui.users.set_selected(0);
        }
        ui.status.set_text("");
        ui.status.remove_css_class("warn");
        ui.entry.set_text("");
        ui.prompt.set_text("PASSWORD");
        ui.entry.set_visibility(false);
        *self.active.borrow_mut() =
            Some(Active { req, user, out: None, _keep: None, pending: None, awaiting: false, pam_said: false });
        self.set_busy(false, "");
        self.present();
    }

    fn present(self: &Rc<Self>) {
        let w = &self.ui.window;
        if let Some(mon) = (self.monitor)() {
            let frame = w.child().expect("frame");
            let (_, h, _, _) = frame.measure(gtk::Orientation::Vertical, WIDTH);
            let x = mon.x + (mon.w as i32 - WIDTH) / 2;
            let y = mon.y + (mon.h as i32 - h) / 2 - mon.h as i32 / 10;
            self.pos.set((x, y.max(mon.y + crate::bar::BAR_HEIGHT + 12)));
        }
        if let Some(id) = x11::xid(w) {
            let (x, y) = self.pos.get();
            let _ = x11::move_xy(id, x, y);
        }
        w.present();
        let weak = Rc::downgrade(self);
        // Focus, then grab the keyboard: with focus_follows_pointer the window
        // manager would otherwise hand the keyboard to whatever the mouse
        // touches (it doesn't manage this window). Retried because a grab
        // fails while another client (e.g. a held hotkey) has one.
        for delay in [30u64, 150, 400, 800, 1500] {
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(a) = weak.upgrade() else { return };
                if !a.ui.window.is_visible() {
                    return;
                }
                if let Some(id) = x11::xid(&a.ui.window) {
                    let (x, y) = a.pos.get();
                    let _ = x11::move_xy(id, x, y);
                    if !a.grabbed.get() {
                        let _ = x11::focus(id);
                        a.grabbed.set(x11::grab_keyboard(&a.ui.window));
                    }
                }
                a.ui.entry.grab_focus();
            });
        }
    }

    /// Start a check: connect to polkit's helper, which runs PAM. Only called
    /// from `submit`, with the typed answer already in `pending`.
    fn run_helper(self: &Rc<Self>) {
        let epoch = self.epoch.get() + 1;
        self.epoch.set(epoch);
        let (user, cookie) = {
            let a = self.active.borrow();
            let Some(a) = a.as_ref() else { return };
            (a.user.clone(), a.req.cookie.clone())
        };
        let (input, out, keep, preamble) = match connect_helper(&user) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("papershell: polkit helper: {e}");
                self.stop_helper();
                self.set_busy(false, "");
                self.set_error("Couldn't start polkit's helper.");
                return;
            }
        };
        if let Some(a) = self.active.borrow_mut().as_mut() {
            a.out = Some(out.clone());
            a._keep = Some(keep);
            a.pam_said = false;
            a.awaiting = false;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let first = format!("{preamble}{cookie}\n");
            if out.write_all_future(first.into_bytes(), glib::Priority::DEFAULT).await.is_err() {
                if let Some(a) = weak.upgrade() {
                    a.stop_helper();
                    a.set_busy(false, "");
                    a.set_error("Couldn't talk to polkit's helper.");
                }
                return;
            }
            let lines = gio::DataInputStream::new(&input);
            loop {
                let line = lines.read_line_utf8_future(glib::Priority::DEFAULT).await;
                let Some(a) = weak.upgrade() else { return };
                if a.epoch.get() != epoch {
                    return; // cancelled or restarted
                }
                match line {
                    Ok(Some(l)) => {
                        if a.on_line(l.trim_end()) {
                            return;
                        }
                    }
                    _ => {
                        // Helper went away without a verdict.
                        a.failed();
                        return;
                    }
                }
            }
        });
    }

    /// Handle one helper line. Returns true when the run is over.
    fn on_line(self: &Rc<Self>, line: &str) -> bool {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let text = unescape(rest);
        match kind {
            "PAM_PROMPT_ECHO_OFF" | "PAM_PROMPT_ECHO_ON" => {
                // First prompt: answer with what the user already typed.
                let (pending, out) = {
                    let mut a = self.active.borrow_mut();
                    let Some(a) = a.as_mut() else { return true };
                    (a.pending.take(), a.out.clone())
                };
                if let (Some(reply), Some(out)) = (pending, out) {
                    glib::spawn_future_local(async move {
                        let _ = out.write_all_future(reply, glib::Priority::DEFAULT).await;
                    });
                    return false;
                }
                // Follow-up question (second factor, …): ask the user.
                if let Some(a) = self.active.borrow_mut().as_mut() {
                    a.awaiting = true;
                }
                let ui = &self.ui;
                ui.entry.set_visibility(kind == "PAM_PROMPT_ECHO_ON");
                ui.prompt.set_text(&prompt_label(&text));
                self.set_busy(false, " ");
                ui.entry.grab_focus();
                false
            }
            "PAM_ERROR_MSG" => {
                if let Some(a) = self.active.borrow_mut().as_mut() {
                    a.pam_said = true;
                }
                self.set_error(&text);
                false
            }
            "PAM_TEXT_INFO" => {
                self.ui.status.remove_css_class("warn");
                self.ui.status.set_text(&text);
                false
            }
            "SUCCESS" => {
                self.finish(true);
                true
            }
            "FAILURE" => {
                self.failed();
                true
            }
            _ => false,
        }
    }

    /// Wrong password, or PAM refused. Say so and wait — never retry on our
    /// own: each attempt counts towards pam_faillock's lockout.
    fn failed(self: &Rc<Self>) {
        let pam_said = match self.active.borrow().as_ref() {
            Some(a) => a.pam_said,
            None => return,
        };
        self.stop_helper();
        self.ui.prompt.set_text("PASSWORD");
        self.ui.entry.set_visibility(false);
        self.set_busy(false, "");
        if !pam_said {
            self.set_error("That didn't work. Try again.");
        }
        self.ui.entry.grab_focus();
    }

    /// Forget the current helper run (its reader stops at the next line).
    fn stop_helper(&self) {
        self.epoch.set(self.epoch.get() + 1);
        let keep = self.active.borrow_mut().as_mut().and_then(|a| {
            a.out = None;
            a.pending = None;
            a.awaiting = false;
            a._keep.take()
        });
        close_helper(keep);
    }

    fn submit(self: &Rc<Self>) {
        if !self.ui.entry.is_sensitive() {
            return;
        }
        let mut reply = self.ui.entry.text().to_string().into_bytes();
        reply.push(b'\n');
        self.ui.entry.set_text("");
        self.set_busy(true, "CHECKING…");
        let follow_up = {
            let mut a = self.active.borrow_mut();
            let Some(a) = a.as_mut() else { return };
            if a.awaiting && a.out.is_some() {
                a.awaiting = false;
                a.out.clone()
            } else {
                a.pending = Some(reply.clone());
                None
            }
        };
        match follow_up {
            Some(out) => {
                glib::spawn_future_local(async move {
                    let _ = out.write_all_future(reply, glib::Priority::DEFAULT).await;
                });
            }
            None => self.run_helper(),
        }
    }

    fn set_busy(&self, busy: bool, status: &str) {
        let ui = &self.ui;
        ui.entry.set_sensitive(!busy);
        ui.ok.set_sensitive(!busy);
        ui.users.set_sensitive(!busy);
        if !status.is_empty() {
            ui.status.remove_css_class("warn");
            ui.status.set_text(status);
        }
    }

    fn set_error(&self, msg: &str) {
        self.ui.status.add_css_class("warn");
        self.ui.status.set_text(msg);
    }

    /// Answer polkitd and move on to the next queued request.
    fn finish(self: &Rc<Self>, ok: bool) {
        self.epoch.set(self.epoch.get() + 1);
        let Some(a) = self.active.borrow_mut().take() else { return };
        self.ui.entry.set_text("");
        if ok {
            a.req.invocation.return_value(None);
        } else {
            a.req.invocation.return_dbus_error(CANCELLED, "cancelled by user");
        }
        close_helper(a._keep);
        let next = self.queue.borrow_mut().pop_front();
        match next {
            Some(r) => self.show(r),
            None => {
                x11::ungrab_keyboard(&self.ui.window);
                self.grabbed.set(false);
                self.ui.window.set_visible(false);
            }
        }
    }

    fn switch_user(self: &Rc<Self>, idx: u32) {
        let name = {
            let mut a = self.active.borrow_mut();
            let Some(a) = a.as_mut() else { return };
            let Some(n) = a.req.users.get(idx as usize).cloned() else { return };
            if n == a.user {
                return;
            }
            a.user = n.clone();
            n
        };
        self.ui.user.set_text(&name);
    }

    // ───────────── UI wiring ─────────────

    fn connect_ui(self: &Rc<Self>) {
        let ui = &self.ui;
        let weak = Rc::downgrade(self);
        ui.window.connect_realize(move |w| {
            let (Some(a), Some(id)) = (weak.upgrade(), x11::xid(w)) else { return };
            let (x, y) = a.pos.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: polkit prompt setup failed: {e}");
            }
        });
        let weak = Rc::downgrade(self);
        ui.entry.connect_activate(move |_| {
            if let Some(a) = weak.upgrade() {
                a.submit();
            }
        });
        let weak = Rc::downgrade(self);
        ui.ok.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.submit();
            }
        });
        let weak = Rc::downgrade(self);
        ui.users.connect_selected_notify(move |d| {
            if let Some(a) = weak.upgrade() {
                a.switch_user(d.selected());
            }
        });
        // Take focus back whenever the window manager moves it away while the
        // prompt is open (focus_follows_pointer). The keyboard grab already
        // keeps keys from reaching other windows; GTK just needs focus to
        // act on them.
        let weak = Rc::downgrade(self);
        ui.window.connect_is_active_notify(move |w| {
            if w.is_active() || !w.is_visible() {
                return;
            }
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(10), move || {
                let Some(a) = weak.upgrade() else { return };
                if a.ui.window.is_visible() && !a.ui.window.is_active() && a.active.borrow().is_some() {
                    if let Some(id) = x11::xid(&a.ui.window) {
                        let _ = x11::focus(id);
                    }
                }
            });
        });

        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, _, _| {
            let Some(a) = weak.upgrade() else { return };
            if let Some(id) = x11::xid(&a.ui.window) {
                let _ = x11::focus(id);
            }
            if !a.grabbed.get() {
                a.grabbed.set(x11::grab_keyboard(&a.ui.window));
            }
            a.ui.entry.grab_focus();
        });
        ui.window.add_controller(click);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(a) = weak.upgrade() {
                    a.finish(false);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        ui.window.add_controller(keys);
        let weak = Rc::downgrade(self);
        ui.cancel.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.finish(false);
            }
        });
    }
}

// ───────────── Helpers ─────────────

/// End a helper run for good. A pending read on the connection would keep
/// it open otherwise, leaving the helper waiting — and when it finally sees
/// EOF, PAM counts that as a failed login.
fn close_helper(keep: Option<glib::Object>) {
    let Some(keep) = keep else { return };
    if let Some(conn) = keep.downcast_ref::<gio::IOStream>() {
        let _ = conn.close(None::<&gio::Cancellable>);
    } else if let Some(p) = keep.downcast_ref::<gio::Subprocess>() {
        p.force_exit();
    }
}

/// Our login session as a polkit subject: (sa{sv}).
fn subject() -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    let kind = match std::env::var("XDG_SESSION_ID") {
        Ok(id) if !id.is_empty() => {
            dict.insert_value("session-id", &id.to_variant());
            "unix-session"
        }
        _ => {
            // No session id in the environment: identify by process instead.
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
            let start: u64 = stat
                .rsplit_once(')')
                .and_then(|(_, r)| r.split_whitespace().nth(19))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            dict.insert_value("pid", &std::process::id().to_variant());
            dict.insert_value("start-time", &start.to_variant());
            "unix-process"
        }
    };
    glib::Variant::tuple_from_iter([kind.to_variant(), dict.end()])
}

/// Connect to polkit's helper: the systemd socket when present (polkit ≥ 126),
/// otherwise the setuid binary. Returns (stdout, stdin, keep-alive, preamble):
/// the socket wants the user name as its first line, the binary takes it as argv.
fn connect_helper(user: &str) -> Result<(gio::InputStream, gio::OutputStream, glib::Object, String), glib::Error> {
    if Path::new(HELPER_SOCKET).exists() {
        let addr = gio::UnixSocketAddress::new(Path::new(HELPER_SOCKET));
        let conn = SocketClientExt::connect(&gio::SocketClient::new(), &addr, None::<&gio::Cancellable>)?;
        return Ok((conn.input_stream(), conn.output_stream(), conn.upcast(), format!("{user}\n")));
    }
    let p = gio::Subprocess::newv(
        &[HELPER_BIN.as_ref(), user.as_ref()],
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE,
    )?;
    let (Some(out), Some(input)) = (p.stdin_pipe(), p.stdout_pipe()) else {
        return Err(glib::Error::new(gio::IOErrorEnum::Failed, "no pipes"));
    };
    Ok((input, out, p.upcast(), String::new()))
}

/// User names allowed to authenticate, from polkit identities. The current
/// user comes first; groups (e.g. wheel) are expanded to their members.
fn candidates(identities: &glib::Variant) -> Vec<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group = std::fs::read_to_string("/etc/group").unwrap_or_default();
    // name, uid, primary gid
    let users: Vec<(&str, u32, u32)> = passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            Some((*f.first()?, f.get(2)?.parse().ok()?, f.get(3)?.parse().ok()?))
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut add = |n: &str| {
        if !n.is_empty() && !out.iter().any(|o| o == n) {
            out.push(n.to_owned());
        }
    };
    for i in 0..identities.n_children() {
        let id = identities.child_value(i);
        let kind = id.child_value(0).get::<String>().unwrap_or_default();
        let dict = glib::VariantDict::new(Some(&id.child_value(1)));
        match kind.as_str() {
            "unix-user" => {
                if let Some(uid) = dict.lookup_value("uid", None).and_then(|v| v.get::<u32>()) {
                    if let Some(u) = users.iter().find(|u| u.1 == uid) {
                        add(u.0);
                    }
                }
            }
            "unix-group" => {
                let Some(gid) = dict.lookup_value("gid", None).and_then(|v| v.get::<u32>()) else { continue };
                for u in users.iter().filter(|u| u.2 == gid) {
                    add(u.0);
                }
                for l in group.lines() {
                    let f: Vec<&str> = l.split(':').collect();
                    if f.get(2).and_then(|g| g.parse::<u32>().ok()) == Some(gid) {
                        for m in f.get(3).copied().unwrap_or("").split(',') {
                            add(m);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    if let Some(name) = users.iter().find(|u| Some(u.1) == me).map(|u| u.0) {
        if let Some(i) = out.iter().position(|o| o == name) {
            let n = out.remove(i);
            out.insert(0, n);
        }
    }
    out
}

/// The helper escapes its messages (g_strescape).
fn unescape(s: &str) -> String {
    s.replace("\\n", " ").replace("\\t", " ").replace("\\\"", "\"").replace("\\\\", "\\").trim().to_owned()
}

/// "Password: " → "PASSWORD"
fn prompt_label(p: &str) -> String {
    let p = p.trim().trim_end_matches(':').trim();
    if p.is_empty() { "PASSWORD".into() } else { p.to_uppercase() }
}

fn fill_details(grid: &gtk::Grid, req: &Request) {
    while let Some(c) = grid.first_child() {
        grid.remove(&c);
    }
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(cmd) = req.details.get("command_line").or_else(|| req.details.get("program")) {
        rows.push(("RUNS", cmd.clone()));
    }
    rows.push(("ACTION", req.action_id.clone()));
    for (i, (k, v)) in rows.iter().enumerate() {
        let key = gtk::Label::new(Some(k));
        key.add_css_class("label-mono");
        key.add_css_class("auth-key");
        key.set_xalign(0.0);
        key.set_valign(gtk::Align::Start);
        let val = gtk::Label::new(Some(v));
        val.add_css_class("auth-val");
        val.set_xalign(0.0);
        val.set_wrap(true);
        val.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        val.set_selectable(false);
        val.set_hexpand(true);
        grid.attach(&key, 0, i as i32, 1, 1);
        grid.attach(&val, 1, i as i32, 1, 1);
    }
}

fn build_ui(app: &gtk::Application) -> Ui {
    let window = gtk::Window::builder()
        .application(app)
        .title("papershell authentication")
        .decorated(false)
        .resizable(false)
        .default_width(WIDTH)
        .build();
    window.add_css_class("papershell");
    window.add_css_class("auth");

    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("auth-frame");
    frame.set_size_request(WIDTH, -1);

    // Header: lock tile + label
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    head.add_css_class("auth-head");
    head.add_css_class("accent-ochre");
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    for c in ["icon-tile", "tinted", "big"] {
        tile.add_css_class(c);
    }
    tile.set_homogeneous(true);
    tile.set_valign(gtk::Align::Center);
    let lock = gtk::Label::new(Some("\u{f023}"));
    lock.add_css_class("icon");
    tile.append(&lock);
    let head_text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    head_text.set_valign(gtk::Align::Center);
    let kicker = gtk::Label::new(Some("AUTHENTICATION REQUIRED"));
    kicker.add_css_class("label-mono");
    kicker.add_css_class("section-title");
    kicker.set_xalign(0.0);
    let message = gtk::Label::new(None);
    message.add_css_class("auth-message");
    message.set_xalign(0.0);
    message.set_wrap(true);
    message.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    message.set_max_width_chars(44);
    head_text.append(&kicker);
    head_text.append(&message);
    head.append(&tile);
    head.append(&head_text);

    // Details: RUNS / ACTION
    let details = gtk::Grid::new();
    details.add_css_class("auth-details");
    details.set_column_spacing(16);
    details.set_row_spacing(6);

    // Password block
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.add_css_class("auth-body");
    let labels = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let prompt = gtk::Label::new(Some("PASSWORD"));
    prompt.add_css_class("label-mono");
    prompt.add_css_class("section-title");
    prompt.set_xalign(0.0);
    prompt.set_hexpand(true);
    let as_label = gtk::Label::new(Some("AS "));
    as_label.add_css_class("label-mono");
    as_label.add_css_class("section-title");
    let user = gtk::Label::new(None);
    user.add_css_class("label-mono");
    user.add_css_class("auth-user");
    let users = gtk::DropDown::from_strings(&[]);
    users.add_css_class("auth-users");
    users.set_visible(false);
    labels.append(&prompt);
    labels.append(&as_label);
    labels.append(&user);
    labels.append(&users);
    let entry = gtk::Entry::new();
    entry.add_css_class("auth-entry");
    entry.set_visibility(false);
    entry.set_input_purpose(gtk::InputPurpose::Password);
    entry.set_hexpand(true);
    let status = gtk::Label::new(None);
    status.add_css_class("auth-status");
    status.set_xalign(0.0);
    status.set_wrap(true);
    body.append(&labels);
    body.append(&entry);
    body.append(&status);

    // Buttons
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.add_css_class("auth-foot");
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::new();
    cancel.add_css_class("btn-outline");
    let cl = gtk::Label::new(Some("CANCEL"));
    cl.add_css_class("label-mono");
    cancel.set_child(Some(&cl));
    let ok = gtk::Button::new();
    ok.add_css_class("btn-solid");
    let ol = gtk::Label::new(Some("AUTHENTICATE"));
    ol.add_css_class("label-mono");
    ok.set_child(Some(&ol));
    buttons.append(&cancel);
    buttons.append(&ok);

    frame.append(&head);
    frame.append(&details);
    frame.append(&body);
    frame.append(&buttons);
    window.set_child(Some(&frame));

    Ui { window, message, details, user, users, prompt, entry, status, ok, cancel }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_labels() {
        assert_eq!(prompt_label("Password: "), "PASSWORD");
        assert_eq!(prompt_label(""), "PASSWORD");
        assert_eq!(prompt_label("Verification code:"), "VERIFICATION CODE");
    }

    #[test]
    fn unescapes_helper_text() {
        assert_eq!(unescape("Swipe your finger\\non the reader"), "Swipe your finger on the reader");
    }

    #[test]
    fn subject_is_well_formed() {
        assert_eq!(subject().type_().as_str(), "(sa{sv})");
    }

    #[test]
    fn current_user_is_a_candidate() {
        let me = std::fs::metadata("/proc/self").unwrap().uid();
        let dict = glib::VariantDict::new(None);
        dict.insert_value("uid", &me.to_variant());
        let id = glib::Variant::tuple_from_iter(["unix-user".to_variant(), dict.end()]);
        let ids = glib::Variant::array_from_iter_with_type(id.type_(), [id.clone()]);
        assert_eq!(candidates(&ids).len(), 1);
    }
}
