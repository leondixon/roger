//! System notifications that lead back to a chat when they are clicked.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub chat_id: Option<String>,
}

#[cfg(target_os = "macos")]
pub use macos::Notifier;

#[cfg(target_os = "macos")]
mod macos {
    use super::Notification;
    use crate::ShellError;
    use anyhow::Result;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, ProtocolObject};
    use objc2::{define_class, msg_send, AnyThread, DefinedClass};
    use objc2_foundation::{
        ns_string, NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString, NSUUID,
    };
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    /// Shows notifications for as long as it lives, and reports clicks on them.
    pub struct Notifier {
        center: Retained<UNUserNotificationCenter>,
        _delegate: Retained<ClickDelegate>,
    }

    impl Notifier {
        /// `on_click` receives the chat of the notification, and may run on any thread.
        pub fn new(on_click: impl Fn(Option<String>) + Send + Sync + 'static) -> Result<Self> {
            // why: the notification center throws an exception, which ends the process, when the
            // program does not run from an app bundle.
            if NSBundle::mainBundle().bundleIdentifier().is_none() {
                return Err(ShellError::Unsupported("notifications outside an app bundle").into());
            }
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = ClickDelegate::new(Box::new(on_click));
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Ok(Self {
                center,
                _delegate: delegate,
            })
        }

        /// macOS asks the user for permission the first time.
        pub fn show(&self, notification: &Notification) {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&notification.title));
            content.setBody(&NSString::from_str(&notification.body));
            if let Some(chat_id) = &notification.chat_id {
                let chat_id: Retained<AnyObject> =
                    Retained::into_super(Retained::into_super(NSString::from_str(chat_id)));
                let info = NSDictionary::from_retained_objects(&[ns_string!("chatId")], &[chat_id]);
                // SAFETY: the dictionary holds one string under a string key, which is what the
                // delegate reads back.
                unsafe { content.setUserInfo(info.cast_unchecked()) };
            }
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSUUID::new().UUIDString(),
                &content,
                None,
            );
            let center = self.center.clone();
            let deliver = RcBlock::new(move |is_granted: Bool, error: *mut NSError| {
                log_error("notification permission", error);
                if is_granted.as_bool() {
                    let done = RcBlock::new(|error| log_error("notification", error));
                    center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
                }
            });
            self.center
                .requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                    &deliver,
                );
        }
    }

    fn log_error(what: &str, error: *mut NSError) {
        // SAFETY: the framework passes null or an error that lives for the length of the call.
        if let Some(error) = unsafe { error.as_ref() } {
            tracing::warn!("{what} failed: {}", error.localizedDescription());
        }
    }

    type OnClick = Box<dyn Fn(Option<String>) + Send + Sync>;

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
        #[unsafe(super(NSObject))]
        #[name = "RogerNotificationDelegate"]
        #[ivars = OnClick]
        struct ClickDelegate;

        unsafe impl NSObjectProtocol for ClickDelegate {}

        unsafe impl UNUserNotificationCenterDelegate for ClickDelegate {
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &block2::DynBlock<dyn Fn()>,
            ) {
                let info = response.notification().request().content().userInfo();
                let chat_id = info
                    .objectForKey(ns_string!("chatId"))
                    .and_then(|id| id.downcast::<NSString>().ok())
                    .map(|id| id.to_string());
                (self.ivars())(chat_id);
                done.call(());
            }
        }
    );

    impl ClickDelegate {
        fn new(on_click: OnClick) -> Retained<Self> {
            let this = Self::alloc().set_ivars(on_click);
            // SAFETY: init is NSObject's designated initializer.
            unsafe { msg_send![super(this), init] }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_bare_binary_gets_an_error_instead_of_a_crash() {
            let error = Notifier::new(|_| {}).err().unwrap();
            assert!(error.to_string().contains("app bundle"));
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Notifier;

#[cfg(not(target_os = "macos"))]
impl Notifier {
    pub fn new(_on_click: impl Fn(Option<String>) + Send + Sync + 'static) -> anyhow::Result<Self> {
        Err(crate::ShellError::Unsupported("notifications").into())
    }

    pub fn show(&self, _notification: &Notification) {}
}
