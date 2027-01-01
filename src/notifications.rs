//! Notifications of the system, for when the person looks at another window:
//! pi is done or waits for an answer.
//!
//! Each system has its own way: the notification center of macOS, the
//! `org.freedesktop.Notifications` service on Linux, toasts on Windows. Where
//! one is missing or refuses, nothing is shown; the app works as before. What
//! a click opens goes to the function given to [`init`].

// The macros of the `objc` crate ask for a cfg that Cargo does not know.
#![allow(unexpected_cfgs)]

use std::sync::OnceLock;

/// What a click on a notification sends to the app, before its target.
const TARGET_PREFIX: &str = "pi-gpui-session:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    /// The line under the title: the project and what happened.
    pub subtitle: String,
    pub body: String,
    /// Opened by a click; a newer notification with the same target replaces
    /// the older one.
    pub target: Target,
    pub sound: bool,
}

/// The session a notification is about, or nothing but the app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub workspace: String,
    pub session: Option<String>,
}

impl Target {
    fn to_message(&self) -> String {
        let target = serde_json::json!([self.workspace, self.session]);
        format!("{TARGET_PREFIX}{target}")
    }

    /// The target in what a click sent; `None` for other messages.
    pub fn from_message(message: &str) -> Option<Self> {
        let target: (String, Option<String>) =
            serde_json::from_str(message.strip_prefix(TARGET_PREFIX)?).ok()?;
        Some(Self {
            workspace: target.0,
            session: target.1,
        })
    }
}

type Clicked = Box<dyn Fn(String) + Send + Sync>;
static CLICKED: OnceLock<Clicked> = OnceLock::new();

fn clicked(message: String) {
    if let Some(deliver) = CLICKED.get() {
        deliver(message);
    }
}

/// Call once, when the app has started. `deliver` gets the message of a
/// clicked notification, on any thread.
pub fn init(deliver: impl Fn(String) + Send + Sync + 'static) {
    CLICKED.set(Box::new(deliver)).ok();
    #[cfg(target_os = "macos")]
    system::init();
}

/// Shows a notification without waiting for the system.
pub fn show(notification: Notification) {
    #[cfg(debug_assertions)]
    if let Some(log) = std::env::var_os("PI_GPUI_NOTIFICATIONS") {
        // For checks: a line in a file instead of a notification.
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::File::options().create(true).append(true).open(log) {
            writeln!(file, "{notification:?}").ok();
        }
        return;
    }
    system::show(notification);
}

/// Takes back what was shown: the person is in the app again.
pub fn clear() {
    system::clear();
}

/// Text from a model or a file as one short line.
pub fn line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| line.chars().any(char::is_alphanumeric))
        .unwrap_or_default();
    // Marks of Markdown say nothing outside of it.
    let plain: String = line
        .trim_start_matches(['#', '>', '-', '*', ' '])
        .chars()
        .filter(|character| !matches!(character, '`' | '*') && !character.is_control())
        .collect();
    crate::sessions::one_line(&plain, 180)
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{CStr, CString};
    use std::sync::Once;

    use block::{Block, ConcreteBlock};
    use objc::declare::ClassDecl;
    use objc::rc::autoreleasepool;
    use objc::runtime::{BOOL, Class, NO, Object, Sel};
    use objc::{class, msg_send, sel, sel_impl};

    use super::Notification;

    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}

    /// `UNAuthorizationOptionSound | UNAuthorizationOptionAlert`.
    const SOUND_AND_ALERT: usize = (1 << 1) | (1 << 2);

    /// `None` outside of an app bundle, where asking for it is a crash.
    fn center() -> Option<*mut Object> {
        // SAFETY: standard Foundation and UserNotifications calls; the center
        // is a singleton that lives as long as the process.
        unsafe {
            let bundle: *mut Object = msg_send![class!(NSBundle), mainBundle];
            let identifier: *mut Object = msg_send![bundle, bundleIdentifier];
            if identifier.is_null() {
                return None;
            }
            let center: *mut Object =
                msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
            (!center.is_null()).then_some(center)
        }
    }

    fn string(text: &str) -> *mut Object {
        let text = CString::new(text.replace('\0', "")).unwrap_or_default();
        // SAFETY: a valid C string; the result is autoreleased.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    extern "C" fn received(
        _: &Object,
        _: Sel,
        _: *mut Object,
        response: *mut Object,
        done: *mut Object,
    ) {
        // SAFETY: called by the system with a UNNotificationResponse and a
        // block that has to be called once.
        unsafe {
            let notification: *mut Object = msg_send![response, notification];
            let request: *mut Object = msg_send![notification, request];
            let identifier: *mut Object = msg_send![request, identifier];
            let utf8: *const std::os::raw::c_char = msg_send![identifier, UTF8String];
            if !utf8.is_null() {
                super::clicked(CStr::from_ptr(utf8).to_string_lossy().into_owned());
            }
            if !done.is_null() {
                (*done.cast::<Block<(), ()>>()).call(());
            }
        }
    }

    pub fn init() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            autoreleasepool(|| {
                let (Some(center), Some(mut delegate)) = (
                    center(),
                    ClassDecl::new("PiGpuiNotifications", class!(NSObject)),
                ) else {
                    return;
                };
                // SAFETY: the method has the signature of the protocol; the
                // delegate is never released, as the center does not keep it.
                unsafe {
                    delegate.add_method(
                        sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
                        received
                            as extern "C" fn(
                                &Object,
                                Sel,
                                *mut Object,
                                *mut Object,
                                *mut Object,
                            ),
                    );
                    let delegate: &Class = delegate.register();
                    let delegate: *mut Object = msg_send![delegate, new];
                    let _: () = msg_send![center, setDelegate: delegate];
                }
            })
        });
    }

    pub fn show(notification: Notification) {
        autoreleasepool(|| {
            let Some(center) = center() else {
                return;
            };
            // Asks the person only the first time; later it answers at once.
            let allowed = ConcreteBlock::new(move |granted: BOOL, _: *mut Object| {
                if granted != NO {
                    autoreleasepool(|| add(&notification));
                }
            });
            let allowed = allowed.copy();
            // SAFETY: the center copies the block.
            unsafe {
                let _: () = msg_send![center,
                    requestAuthorizationWithOptions: SOUND_AND_ALERT
                    completionHandler: &*allowed];
            }
        });
    }

    fn add(notification: &Notification) {
        let Some(center) = center() else {
            return;
        };
        // SAFETY: standard UserNotifications calls, allowed on any thread;
        // `new` is balanced by `autorelease`.
        unsafe {
            let content: *mut Object = msg_send![class!(UNMutableNotificationContent), new];
            let content: *mut Object = msg_send![content, autorelease];
            let _: () = msg_send![content, setTitle: string(&notification.title)];
            let _: () = msg_send![content, setSubtitle: string(&notification.subtitle)];
            let _: () = msg_send![content, setBody: string(&notification.body)];
            if notification.sound {
                let sound: *mut Object = msg_send![class!(UNNotificationSound), defaultSound];
                let _: () = msg_send![content, setSound: sound];
            }
            let nothing = std::ptr::null_mut::<Object>();
            // The identifier is what comes back with a click.
            let request: *mut Object = msg_send![class!(UNNotificationRequest),
                requestWithIdentifier: string(&notification.target.to_message())
                content: content
                trigger: nothing];
            let _: () = msg_send![center,
                addNotificationRequest: request
                withCompletionHandler: nothing];
        }
    }

    pub fn clear() {
        autoreleasepool(|| {
            if let Some(center) = center() {
                // SAFETY: a method without arguments.
                unsafe {
                    let _: () = msg_send![center, removeAllDeliveredNotifications];
                }
            }
        });
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use std::collections::HashMap;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};

    use zbus::blocking::{Connection, MessageIterator};
    use zbus::zvariant::Value;

    use super::Notification;

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    enum Order {
        Show(Notification),
        Clear,
    }

    /// The notifications on screen: their number and what a click opens.
    type Shown = Arc<Mutex<HashMap<u32, String>>>;

    /// A thread of its own, as the service may take its time.
    fn send(order: Order) {
        static ORDERS: OnceLock<Sender<Order>> = OnceLock::new();
        let orders = ORDERS.get_or_init(|| {
            let (sender, orders) = channel();
            std::thread::spawn(move || {
                let connection = match Connection::session() {
                    Ok(connection) => connection,
                    Err(error) => {
                        eprintln!("pi-gpui: no notifications: {error}");
                        return;
                    }
                };
                let shown = Shown::default();
                std::thread::spawn({
                    let (connection, shown) = (connection.clone(), shown.clone());
                    move || listen(&connection, &shown)
                });
                for order in orders {
                    let done = match order {
                        Order::Show(notification) => show_now(&connection, &shown, &notification),
                        Order::Clear => clear_now(&connection, &shown),
                    };
                    if let Err(error) = done {
                        eprintln!("pi-gpui: notification not shown: {error}");
                    }
                }
            });
            sender
        });
        orders.send(order).ok();
    }

    fn show_now(
        connection: &Connection,
        shown: &Shown,
        notification: &Notification,
    ) -> zbus::Result<()> {
        let target = notification.target.to_message();
        let replaces = shown
            .lock()
            .unwrap()
            .iter()
            .find(|(_, other)| **other == target)
            .map_or(0, |(id, _)| *id);
        // Services may read the body as markup.
        let body = [&notification.subtitle, &notification.body]
            .into_iter()
            .filter(|line| !line.is_empty())
            .map(|line| super::escape(line))
            .collect::<Vec<_>>()
            // One line, as GNOME makes it one anyway.
            .join(": ");
        let mut hints: HashMap<&str, Value> = HashMap::new();
        hints.insert("desktop-entry", "pi-gpui".into());
        if notification.sound {
            hints.insert("sound-name", "message-new-instant".into());
        }
        let answer = connection.call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Notify",
            &(
                "Pi GPUI",
                replaces,
                "pi-gpui",
                notification.title.as_str(),
                body.as_str(),
                // The action of a click on the notification itself.
                ["default", ""].as_slice(),
                hints,
                -1i32,
            ),
        )?;
        let id: u32 = answer.body().deserialize()?;
        shown.lock().unwrap().insert(id, target);
        Ok(())
    }

    fn clear_now(connection: &Connection, shown: &Shown) -> zbus::Result<()> {
        let ids: Vec<u32> = shown.lock().unwrap().drain().map(|(id, _)| id).collect();
        for id in ids {
            connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "CloseNotification", &id)?;
        }
        Ok(())
    }

    fn listen(connection: &Connection, shown: &Shown) {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(SERVICE)
            .map(|rule| rule.build());
        let Some(messages) = rule
            .ok()
            .and_then(|rule| MessageIterator::for_match_rule(rule, connection, None).ok())
        else {
            return;
        };
        for message in messages.flatten() {
            let header = message.header();
            let Some(signal) = header.member() else {
                continue;
            };
            match signal.as_str() {
                "ActionInvoked" => {
                    if let Ok((id, _)) = message.body().deserialize::<(u32, String)>()
                        && let Some(target) = shown.lock().unwrap().remove(&id)
                    {
                        super::clicked(target);
                    }
                }
                "NotificationClosed" => {
                    if let Ok((id, _)) = message.body().deserialize::<(u32, u32)>() {
                        shown.lock().unwrap().remove(&id);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn show(notification: Notification) {
        send(Order::Show(notification));
    }

    pub fn clear() {
        send(Order::Clear);
    }
}

#[cfg(target_os = "windows")]
mod system {
    use std::sync::Mutex;

    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::{HSTRING, Result, w};

    use super::Notification;

    /// Toasts belong to an app the system knows by this name.
    const APP: &str = "dev.pi-gpui.app";

    /// On screen or in the action center: a click reaches only what is kept.
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());
    const KEPT: usize = 32;

    pub fn show(notification: Notification) {
        std::thread::spawn(move || {
            if let Err(error) = show_now(&notification) {
                eprintln!("pi-gpui: notification not shown: {error}");
            }
        });
    }

    /// The name in the notification; the app has no installer to do it.
    fn register() -> Result<()> {
        let name: Vec<u16> = "Pi GPUI\0".encode_utf16().collect();
        // SAFETY: the data is a string with its end, and its size in bytes.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{APP}")),
                w!("DisplayName"),
                REG_SZ.0,
                Some(name.as_ptr().cast()),
                (name.len() * 2) as u32,
            )
        }
        .ok()
    }

    fn show_now(notification: &Notification) -> Result<()> {
        register()?;
        let lines: String = [
            &notification.title,
            &notification.subtitle,
            &notification.body,
        ]
        .into_iter()
        .filter(|line| !line.is_empty())
        .map(|line| format!("<text>{}</text>", super::escape(line)))
        .collect();
        let silent = !notification.sound;
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(format!(
            "<toast><visual><binding template=\"ToastGeneric\">{lines}</binding></visual>\
             <audio silent=\"{silent}\"/></toast>"
        )))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        let target = notification.target.to_message();
        // A tag holds 64 characters, less than a path.
        toast.SetTag(&HSTRING::from(super::short_name(&target)))?;
        toast.SetGroup(&HSTRING::from("sessions"))?;
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            super::clicked(target.clone());
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?.Show(&toast)?;
        let mut shown = SHOWN.lock().unwrap();
        if shown.len() >= KEPT {
            shown.remove(0);
        }
        shown.push(toast);
        Ok(())
    }

    pub fn clear() {
        if std::mem::take(&mut *SHOWN.lock().unwrap()).is_empty() {
            return;
        }
        std::thread::spawn(|| {
            ToastNotificationManager::History()
                .and_then(|history| history.ClearWithId(&HSTRING::from(APP)))
                .ok();
        });
    }
}

/// Text inside XML or the markup of a notification.
#[cfg(any(not(target_os = "macos"), test))]
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            // Not allowed in XML at all.
            _ if character.is_control() && character != '\n' => {}
            _ => escaped.push(character),
        }
    }
    escaped
}

/// A short name that is the same for the same text.
#[cfg(any(target_os = "windows", test))]
fn short_name(text: &str) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_names_its_session() {
        let target = Target {
            workspace: "/ssh:mini:/home/me/my \"app\"".into(),
            session: Some("/ssh:mini:/home/me/a.jsonl".into()),
        };
        assert_eq!(Target::from_message(&target.to_message()), Some(target));
        let app = Target::default();
        assert_eq!(Target::from_message(&app.to_message()), Some(app));
        assert_eq!(Target::from_message("activate"), None);
        assert_eq!(Target::from_message("pi-gpui-session:nonsense"), None);
    }

    #[test]
    fn the_body_is_the_first_line_that_says_something() {
        assert_eq!(
            line("\n---\n## **Done**: `pull` retries\nmore"),
            "Done: pull retries"
        );
        assert_eq!(line(""), "");
    }

    #[test]
    fn text_cannot_become_markup() {
        assert_eq!(escape("a <b>&\"\u{1b}"), "a &lt;b&gt;&amp;&quot;");
        assert!(short_name(&"x".repeat(900)).len() <= 64);
    }
}
