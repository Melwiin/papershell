//! `org.freedesktop.Notifications` (version 1.2 of the specification).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::{gio, glib, prelude::*};

use super::model::{Notification, Urgency, actions, clean, picture_ok};
use super::{Center, Closed};

pub const NAME: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";

const XML: &str = r#"
<node><interface name="org.freedesktop.Notifications">
  <method name="GetCapabilities"><arg type="as" direction="out"/></method>
  <method name="Notify">
    <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
    <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
    <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/>
  </method>
  <method name="CloseNotification"><arg type="u" direction="in"/></method>
  <method name="GetServerInformation">
    <arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/>
  </method>
  <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
  <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
</interface></node>"#;

const CAPABILITIES: [&str; 6] = ["body", "body-markup", "body-hyperlinks", "actions", "icon-static", "persistence"];

pub struct Server {
    conn: gio::DBusConnection,
    _object: gio::RegistrationId,
    _name: gio::OwnerId,
}

impl Server {
    fn emit(&self, signal: &str, args: glib::Variant) {
        if let Err(e) = self.conn.emit_signal(None, PATH, NAME, signal, Some(&args)) {
            eprintln!("papershell: {signal}: {e}");
        }
    }
    pub fn closed(&self, id: u32, why: Closed) {
        self.emit("NotificationClosed", (id, why as u32).to_variant());
    }
    pub fn invoked(&self, id: u32, action: &str) {
        self.emit("ActionInvoked", (id, action).to_variant());
    }
}

pub fn start(center: &Rc<Center>) {
    let weak = Rc::downgrade(center);
    glib::spawn_future_local(async move {
        let Some(c) = weak.upgrade() else { return };
        match serve(&c).await {
            Ok(s) => *c.server.borrow_mut() = Some(s),
            Err(e) => eprintln!("papershell: notifications: {e}"),
        }
    });
}

async fn serve(center: &Rc<Center>) -> Result<Server, glib::Error> {
    let conn = gio::bus_get_future(gio::BusType::Session).await?;
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let iface = node.lookup_interface(NAME).expect("interface");
    let weak = Rc::downgrade(center);
    let object = conn
        .register_object(PATH, &iface)
        .method_call(move |_, _, _, _, method, args, inv| {
            let Some(c) = weak.upgrade() else {
                return inv.return_dbus_error("org.freedesktop.DBus.Error.Failed", "shutting down");
            };
            match method {
                "Notify" => {
                    let (n, picture) = read(&args);
                    let id = c.add(n, picture);
                    inv.return_value(Some(&(id,).to_variant()));
                }
                "CloseNotification" => {
                    inv.return_value(None);
                    c.close(args.child_value(0).get().unwrap_or(0), Closed::ByApp);
                }
                "GetCapabilities" => {
                    let v: Vec<String> = CAPABILITIES.iter().map(|s| s.to_string()).collect();
                    inv.return_value(Some(&(v,).to_variant()));
                }
                "GetServerInformation" => inv.return_value(Some(
                    &("papershell", "papershell", env!("CARGO_PKG_VERSION"), "1.2").to_variant(),
                )),
                _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
            }
        })
        .build()?;
    // Not replaceable: another daemon being started must not take over.
    let name = gio::bus_own_name_on_connection(
        &conn,
        NAME,
        gio::BusNameOwnerFlags::REPLACE,
        |_, _| eprintln!("papershell: notifications ready"),
        |_, _| eprintln!("papershell: notifications: another daemon is running (dunst?); waiting for it to go"),
    );
    Ok(Server { conn, _object: object, _name: name })
}

/// `file:///x` or `/x`, if it exists.
pub fn local_file(s: &str) -> Option<PathBuf> {
    let p = match s.strip_prefix("file://") {
        Some(_) => gio::File::for_uri(s).path()?,
        None => PathBuf::from(s),
    };
    (p.is_absolute() && p.is_file()).then_some(p)
}

pub fn load_picture(p: &Path) -> Option<Pixbuf> {
    let (_, w, h) = Pixbuf::file_info(p)?;
    if w <= 0 || h <= 0 || w > 8192 || h > 8192 {
        return None;
    }
    // More than a popup needs, less than a photo weighs.
    let scale = (900.0 / w.max(h) as f64).min(1.0);
    let (w, h) = ((w as f64 * scale) as i32, (h as f64 * scale) as i32);
    Pixbuf::from_file_at_scale(p, w.max(1), h.max(1), true).ok()
}

fn read(args: &glib::Variant) -> (Notification, Option<Pixbuf>) {
    let s = |i: usize| args.child_value(i).get::<String>().unwrap_or_default();
    let hints = args.child_value(6);
    let dict = glib::VariantDict::new(Some(&hints));
    let hint = |k: &str| dict.lookup_value(k, None);
    let text = |k: &str| hint(k).and_then(|v| v.str().map(str::to_owned)).unwrap_or_default();
    let flag = |k: &str| hint(k).and_then(|v| v.get::<bool>()).unwrap_or(false);
    let first = |keys: &[&str]| keys.iter().map(|k| text(k)).find(|t| !t.is_empty()).unwrap_or_default();

    let image = first(&["image-path", "image_path"]);
    let data = ["image-data", "image_data", "icon_data"].iter().find_map(|k| hint(k)).and_then(|v| picture(&v));
    let desktop_entry = text("desktop-entry");
    let mut app = s(0);
    if app.trim().is_empty() {
        app = if desktop_entry.is_empty() { "Unknown".into() } else { desktop_entry.clone() };
    }
    let n = Notification {
        id: args.child_value(1).get().unwrap_or(0),
        app: app.trim().chars().take(80).collect(),
        icon: s(2),
        desktop_entry,
        title: s(3).trim().chars().take(300).collect(),
        body: clean(&s(4)),
        actions: actions(&args.child_value(5).get::<Vec<String>>().unwrap_or_default()),
        urgency: Urgency::from_byte(hint("urgency").and_then(|v| v.get::<u8>()).unwrap_or(1)),
        progress: hint("value")
            .and_then(|v| v.get::<i32>().or_else(|| v.get::<u32>().map(|u| u.min(100) as i32)))
            .filter(|v| *v >= 0)
            .map(|v| v.min(100) as u32),
        timeout: args.child_value(7).get().unwrap_or(-1),
        transient: flag("transient"),
        resident: flag("resident"),
        tag: first(&["x-papershell-tag", "x-canonical-private-synchronous", "private-synchronous", "x-dunst-stack-tag"]),
        image: image.clone(),
        ..Default::default()
    };
    let picture = data.or_else(|| local_file(&image).and_then(|p| load_picture(&p)));
    (n, picture)
}

/// The image-data hint: raw pixels.
fn picture(v: &glib::Variant) -> Option<Pixbuf> {
    if v.type_().as_str() != "(iiibiiay)" {
        return None;
    }
    let int = |i: usize| v.child_value(i).get::<i32>().unwrap_or(0);
    let (w, h, stride, bits, channels) = (int(0), int(1), int(2), int(4), int(5));
    let alpha = v.child_value(3).get::<bool>().unwrap_or(false);
    let data = v.child_value(6);
    let pixels = data.fixed_array::<u8>().ok()?;
    if !picture_ok(w, h, stride, alpha, bits, channels, pixels.len()) {
        return None;
    }
    let pb = Pixbuf::from_bytes(&glib::Bytes::from(pixels), Colorspace::Rgb, alpha, 8, w, h, stride);
    Some(pb)
}
