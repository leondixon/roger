use super::diagram::{diagram_page, DIAGRAM_CSP};
use super::media::{media_mime, player_page, requested_range, PLAYER_CSP};
use super::{authorization, WebBackend, HTML_CSP};
use crate::macos::nsview_from_winit;
use crate::opener::open_external;
use crate::url_policy::{decide_navigation, is_same_origin, FrameNavigation, NavigationDecision};
use crate::ShellError;
use anyhow::{anyhow, bail, Context, Result};
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSImage, NSMenu, NSResponder, NSView};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{
    ns_string, NSData, NSDictionary, NSError, NSHTTPURLResponse, NSMutableCopying,
    NSMutableURLRequest, NSObject, NSObjectNSDelayedPerforming, NSObjectProtocol, NSOperationQueue,
    NSPoint, NSRect, NSSize, NSString, NSURLRequest, NSURLResponse, NSURLSession,
    NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask,
    NSURLSessionDelegate, NSURLSessionResponseDisposition, NSURLSessionTask,
    NSURLSessionTaskDelegate, NSURL,
};
use objc2_quartz_core::{CAShapeLayer, CATransaction};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKContentWorld, WKFrameInfo, WKMediaCaptureType, WKNavigation,
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKPermissionDecision, WKScriptMessage, WKScriptMessageHandler,
    WKSecurityOrigin, WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    WKWindowFeatures,
};
use roger_core::{
    DiagramColors, PageExit, Rect, Size, WebContent, WebEvent, WebEventKind, WebSurface,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use url::Url;

const SCHEME: &str = "roger-web";
const PAGE_URL: &str = "roger-web://page/";
const MEDIA_URL: &str = "roger-web://page/media";
const MESSAGE_HANDLER: &str = "roger";
const FILE_CHUNK_BYTES: u64 = 1024 * 1024;
const GESTURE_LIFETIME: Duration = Duration::from_secs(1);
const ESCAPE_KEY: u16 = 53;
const NS_URL_ERROR_CANCELLED: isize = -999;
const WEBKIT_ERROR_INTERRUPTED_BY_POLICY: isize = 102;

// why: this runs in its own script world, so a page cannot replace it or reach the native handler.
// Events that `post_message` fires are not trusted events, which keeps them from echoing back.
const BRIDGE_SCRIPT: &str = r#"
window.addEventListener('message', (event) => {
  if (!event.isTrusted || event.source !== window) return;
  const json = JSON.stringify(event.data);
  if (json !== undefined && json.length <= 4 * 1024 * 1024) {
    webkit.messageHandlers.roger.postMessage(json);
  }
});
"#;

const REMOVED_MENU_ITEMS: [&str; 9] = [
    "WKMenuItemIdentifierDownloadImage",
    "WKMenuItemIdentifierDownloadLinkedFile",
    "WKMenuItemIdentifierDownloadMedia",
    "WKMenuItemIdentifierGoBack",
    "WKMenuItemIdentifierGoForward",
    "WKMenuItemIdentifierOpenFrameInNewWindow",
    "WKMenuItemIdentifierOpenImageInNewWindow",
    "WKMenuItemIdentifierOpenLinkInNewWindow",
    "WKMenuItemIdentifierReload",
];

type EventSink = Rc<dyn Fn(WebEvent)>;
type SchemeTask = ProtocolObject<dyn WKURLSchemeTask>;

/// Keeps one native page per declared [`WebSurface`].
pub struct WebHost {
    parent: Retained<NSView>,
    backend: Option<WebBackend>,
    on_event: EventSink,
    pages: HashMap<String, Page>,
    mtm: MainThreadMarker,
}

struct Page {
    content: WebContent,
    container: Retained<WebContainer>,
    view: Retained<PageView>,
    delegate: Retained<PageDelegate>,
    placement: Option<Placement>,
}

#[derive(Debug, Clone, PartialEq)]
struct Placement {
    bounds: Rect,
    visible: Rect,
    regions: Vec<Rect>,
    corner_radius: f32,
    scale: f32,
}

impl WebHost {
    /// `on_event` runs on the main thread, during the run loop and never inside a `WebHost` call
    /// other than [`WebHost::sync`], which reports content it cannot load.
    pub fn new(
        window: &winit::window::Window,
        backend: Option<WebBackend>,
        on_event: impl Fn(WebEvent) + 'static,
    ) -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        Ok(Self {
            parent: nsview_from_winit(window)?,
            backend,
            on_event: Rc::new(on_event),
            pages: HashMap::new(),
            mtm,
        })
    }

    /// Makes the native pages match `surfaces`. Call it after every frame. `scale` is the UI zoom.
    pub fn sync(&mut self, surfaces: &[WebSurface], viewport: Size, scale: f32) {
        let declared: HashSet<&str> = surfaces.iter().map(|s| s.id.as_str()).collect();
        let parent = &self.parent;
        self.pages.retain(|id, page| {
            let keep = declared.contains(id.as_str());
            if !keep {
                page.close(parent);
            }
            keep
        });

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for surface in surfaces {
            let is_current = self
                .pages
                .get(&surface.id)
                .is_some_and(|page| page.content == surface.content);
            if !is_current {
                if let Some(stale) = self.pages.remove(&surface.id) {
                    stale.close(&self.parent);
                }
                match self.open(surface) {
                    Ok(page) => {
                        self.pages.insert(surface.id.clone(), page);
                    }
                    Err(error) => (self.on_event)(WebEvent {
                        surface_id: surface.id.clone(),
                        kind: WebEventKind::Failed(format!("{error:#}")),
                    }),
                }
            }
            if let Some(page) = self.pages.get_mut(&surface.id) {
                page.place(&self.parent, surface, viewport, scale);
            }
        }
        CATransaction::commit();
    }

    /// Fires a `message` event in the page. Fails when the surface is not in the latest frame.
    pub fn post_message(&self, surface_id: &str, json: &str) -> Result<()> {
        serde_json::from_str::<serde::de::IgnoredAny>(json)
            .with_context(|| format!("message for web surface {surface_id:?} is not JSON"))?;
        let literal = serde_json::to_string(json)?;
        let script = format!(
            "window.dispatchEvent(new MessageEvent('message', \
             {{ data: JSON.parse({literal}), source: window }}));"
        );
        let page = self.page(surface_id)?;
        // SAFETY: the script is a plain string and WebKit copies it before returning.
        unsafe {
            page.view
                .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(&script),
                    None,
                    &WKContentWorld::pageWorld(self.mtm),
                    None,
                );
        }
        Ok(())
    }

    /// Gives the page the keyboard. False while the page cannot be seen.
    pub fn enter(&self, surface_id: &str) -> bool {
        self.pages.get(surface_id).is_some_and(|page| {
            !page.container.isHidden()
                && (page.has_keyboard(&self.parent)
                    || self
                        .parent
                        .window()
                        .is_some_and(|window| window.makeFirstResponder(Some(&page.view))))
        })
    }

    /// The page that has the keyboard.
    pub fn entered(&self) -> Option<&str> {
        self.pages
            .iter()
            .find_map(|(id, page)| page.has_keyboard(&self.parent).then_some(id.as_str()))
    }

    /// Gives the keyboard back to the canvas.
    pub fn leave(&self) {
        for page in self.pages.values() {
            page.release_focus(&self.parent);
        }
    }

    /// Takes a PNG of the page as it looks now, including parts that are clipped or covered.
    /// WebKit does not answer until the window itself can be seen.
    pub fn capture_png(
        &self,
        surface_id: &str,
        on_done: impl Fn(Result<Vec<u8>>) + 'static,
    ) -> Result<()> {
        let page = self.page(surface_id)?;
        let handler = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            // SAFETY: WebKit passes either a live image or a live error for the length of the call.
            let result = match unsafe { (image.as_ref(), error.as_ref()) } {
                (Some(image), _) => crate::clipboard::png_from_image(image),
                (None, Some(error)) => Err(anyhow!("{}", error.localizedDescription())),
                (None, None) => Err(anyhow!("WebKit returned no picture")),
            };
            on_done(result);
        });
        // SAFETY: the block outlives the call because WebKit copies it.
        unsafe {
            page.view
                .takeSnapshotWithConfiguration_completionHandler(None, &handler);
        }
        Ok(())
    }

    fn page(&self, surface_id: &str) -> Result<&Page> {
        self.pages
            .get(surface_id)
            .ok_or_else(|| anyhow!("there is no web surface {surface_id:?}"))
    }

    fn open(&self, surface: &WebSurface) -> Result<Page> {
        let source = PageSource::new(&surface.content, self.backend.as_ref())?;
        let request = source.request()?;
        let container = WebContainer::new(self.mtm);
        let delegate = PageDelegate::new(
            self.mtm,
            DelegateIvars {
                surface_id: surface.id.clone(),
                on_event: Rc::clone(&self.on_event),
                backend_origin: self.backend.as_ref().map(|b| b.origin().clone()),
                source,
                container: Weak::from_retained(&container),
                view: RefCell::new(Weak::default()),
                session: RefCell::new(None),
                transfers: RefCell::new(Vec::new()),
                has_failed: Cell::new(false),
            },
        );
        let (surface_id, on_event) = (surface.id.clone(), Rc::clone(&self.on_event));
        let view = PageView::new(
            self.mtm,
            &configuration(&delegate, self.mtm),
            PageViewIvars {
                last_input: Cell::new(None),
                canvas: Weak::from_retained(&self.parent),
                exit: Cell::new(PageExit::Other),
                on_focus: Box::new(move |kind| {
                    on_event(WebEvent {
                        surface_id: surface_id.clone(),
                        kind,
                    });
                }),
            },
        );
        *delegate.ivars().view.borrow_mut() = Weak::from_retained(&view);
        // SAFETY: the page owns the delegate for as long as the view, and clears both in `close`.
        unsafe {
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setAllowsLinkPreview(false);
            if std::env::var_os("ROGER_DEV").is_some_and(|v| v == "1") {
                view.setInspectable(true);
            }
        }
        container.addSubview(&view);
        self.parent.addSubview(&container);
        // SAFETY: the request is fully built and WebKit copies it.
        unsafe { view.loadRequest(&request) };
        Ok(Page {
            content: surface.content.clone(),
            container,
            view,
            delegate,
            placement: None,
        })
    }
}

impl Drop for WebHost {
    fn drop(&mut self) {
        for page in self.pages.values() {
            page.close(&self.parent);
        }
    }
}

impl Page {
    fn place(&mut self, parent: &NSView, surface: &WebSurface, viewport: Size, scale: f32) {
        let scaled =
            |r: Rect| Rect::new(r.x * scale, r.y * scale, r.width * scale, r.height * scale);
        let in_points = WebSurface {
            id: String::new(),
            content: WebContent::Html {
                html: String::new(),
            },
            bounds: scaled(surface.bounds),
            clip: surface.clip.map(scaled),
            occluders: surface.occluders.iter().copied().map(scaled).collect(),
            corner_radius: surface.corner_radius * scale,
        };
        let points = Size::new(viewport.width * scale, viewport.height * scale);
        let regions = in_points.visible_regions(points);
        let visible = regions.iter().copied().reduce(union).unwrap_or_default();
        let placement = Placement {
            bounds: in_points.bounds,
            visible,
            regions,
            corner_radius: in_points.corner_radius,
            scale,
        };
        if self.placement.as_ref() == Some(&placement) {
            return;
        }

        self.container.show(&placement);
        if placement.regions.is_empty() {
            self.release_focus(parent);
        } else {
            self.view.setFrame(ns_rect(Rect {
                x: placement.bounds.x.round() - visible.x,
                y: placement.bounds.y.round() - visible.y,
                ..placement.bounds
            }));
            // SAFETY: plain property setter.
            unsafe { self.view.setPageZoom(f64::from(scale)) };
        }
        self.placement = Some(placement);
    }

    // why: AppKit leaves the keyboard with no owner when the focused view goes away, and winit
    // would then receive no keys at all.
    fn release_focus(&self, parent: &NSView) {
        if let Some(window) = parent.window().filter(|_| self.has_keyboard(parent)) {
            window.makeFirstResponder(Some(parent));
        }
    }

    fn has_keyboard(&self, parent: &NSView) -> bool {
        parent
            .window()
            .and_then(|window| window.firstResponder())
            .and_then(|responder| responder.downcast::<NSView>().ok())
            .is_some_and(|view| view.isDescendantOf(&self.container))
    }

    fn close(&self, parent: &NSView) {
        self.release_focus(parent);
        self.delegate.cancel_transfers();
        // SAFETY: detaching the delegates first stops callbacks into a page that is going away.
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view.stopLoading();
        }
        self.container.removeFromSuperview();
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

fn ns_rect(rect: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.x.into(), rect.y.into()),
        NSSize::new(rect.width.into(), rect.height.into()),
    )
}

fn configuration(
    delegate: &PageDelegate,
    mtm: MainThreadMarker,
) -> Retained<WKWebViewConfiguration> {
    // SAFETY: every object is created and used on the main thread, and WebKit retains the handlers.
    unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(delegate)),
            &NSString::from_str(SCHEME),
        );
        config.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::Audio);
        let preferences = config.preferences();
        preferences.setJavaScriptCanOpenWindowsAutomatically(false);
        preferences.setElementFullscreenEnabled(true);

        let world = WKContentWorld::worldWithName(ns_string!("roger-bridge"), mtm);
        let controller: Retained<WKUserContentController> = config.userContentController();
        controller.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(delegate),
            &world,
            &NSString::from_str(MESSAGE_HANDLER),
        );
        controller.addUserScript(
            &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                mtm.alloc(),
                &NSString::from_str(BRIDGE_SCRIPT),
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
                &world,
            ),
        );
        config
    }
}

struct ContainerIvars {
    regions: RefCell<Vec<Rect>>,
    has_content: Cell<bool>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond calling its initializer, and the
    // class does not implement Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RogerWebContainer"]
    #[ivars = ContainerIvars]
    struct WebContainer;

    impl WebContainer {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            let at = roger_core::Point::new(point.x as f32, point.y as f32);
            let is_page = self.ivars().regions.borrow().iter().any(|r| r.contains(at));
            if is_page {
                // SAFETY: forwards the message with the argument AppKit supplied.
                unsafe { msg_send![super(self), hitTest: point] }
            } else {
                None
            }
        }

        // why: WebKit passes on the keys a page did not use. The canvas would take letters for
        // text typed into its own field, so only Escape and shortcuts leave the page.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if event.keyCode() == ESCAPE_KEY {
                self.escape();
            } else if event.modifierFlags().contains(NSEventModifierFlags::Command) {
                // SAFETY: forwards the event AppKit supplied.
                unsafe { msg_send![super(self), keyDown: event] }
            }
        }

        // why: WebKit turns an unused Escape into this command instead of passing on the key.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.escape();
        }
    }
);

impl WebContainer {
    fn escape(&self) {
        for view in self.subviews() {
            if let Ok(page) = view.downcast::<PageView>() {
                page.leave(PageExit::Escape);
            }
        }
    }

    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ContainerIvars {
            regions: RefCell::new(Vec::new()),
            has_content: Cell::new(false),
        });
        // SAFETY: initWithFrame: is NSView's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setWantsLayer(true);
        this.setClipsToBounds(true);
        this.setHidden(true);
        this
    }

    fn show(&self, placement: &Placement) {
        *self.ivars().regions.borrow_mut() = placement.regions.clone();
        self.refresh_visibility();
        if placement.regions.is_empty() {
            return;
        }
        self.setFrame(ns_rect(placement.visible));
        let Some(layer) = self.layer() else {
            return;
        };
        let is_whole = placement.regions.len() == 1;
        let is_unclipped = placement.visible.width >= placement.bounds.width - 1.0
            && placement.visible.height >= placement.bounds.height - 1.0;
        layer.setCornerRadius(if is_unclipped {
            placement.corner_radius.into()
        } else {
            0.0
        });
        layer.setMasksToBounds(true);
        if is_whole {
            // SAFETY: clearing the mask releases the layer this view installed.
            unsafe { layer.setMask(None) };
            return;
        }
        let path = CGMutablePath::new();
        for region in &placement.regions {
            let local = ns_rect(Rect {
                x: region.x - placement.visible.x,
                y: region.y - placement.visible.y,
                ..*region
            });
            // SAFETY: a null transform means identity, and the path is alive.
            unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), local) };
        }
        let mask = CAShapeLayer::new();
        mask.setPath(Some(&path));
        // SAFETY: the mask layer is new, so it has no superlayer.
        unsafe { layer.setMask(Some(&mask)) };
    }

    fn reveal(&self) {
        self.ivars().has_content.set(true);
        self.refresh_visibility();
    }

    // why: an empty web view is white, which would flash over a dark canvas while a page loads.
    fn refresh_visibility(&self) {
        let is_visible =
            self.ivars().has_content.get() && !self.ivars().regions.borrow().is_empty();
        self.setHidden(!is_visible);
    }
}

struct PageViewIvars {
    last_input: Cell<Option<Instant>>,
    canvas: Weak<NSView>,
    exit: Cell<PageExit>,
    on_focus: Box<dyn Fn(WebEventKind)>,
}

define_class!(
    // SAFETY: WKWebView allows subclassing, every override calls super, and the class does not
    // implement Drop.
    #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RogerPageView"]
    #[ivars = PageViewIvars]
    struct PageView;

    impl PageView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: forwards the event AppKit supplied.
            unsafe { msg_send![super(self), mouseDown: event] }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: forwards the event AppKit supplied.
            unsafe { msg_send![super(self), mouseUp: event] }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: forwards the event AppKit supplied.
            unsafe { msg_send![super(self), keyDown: event] }
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: plain forwarding.
            let accepted: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if accepted {
                self.ivars().exit.set(PageExit::Other);
                (self.ivars().on_focus)(WebEventKind::Entered);
            }
            accepted
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: plain forwarding.
            let accepted: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if accepted {
                let exit = self.ivars().exit.replace(PageExit::Other);
                (self.ivars().on_focus)(WebEventKind::Left(exit));
            }
            accepted
        }

        // why: the canvas decides where Tab goes. AppKit must not pick a page by itself.
        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            false
        }

        // why: WebKit asks for these views when Tab moves past either end of the page.
        #[unsafe(method_id(nextValidKeyView))]
        fn next_valid_key_view(&self) -> Option<Retained<NSView>> {
            self.ivars().exit.set(PageExit::Next);
            self.ivars().canvas.load()
        }

        #[unsafe(method_id(previousValidKeyView))]
        fn previous_valid_key_view(&self) -> Option<Retained<NSView>> {
            self.ivars().exit.set(PageExit::Previous);
            self.ivars().canvas.load()
        }

        #[unsafe(method(willOpenMenu:withEvent:))]
        fn will_open_menu(&self, menu: &NSMenu, event: &NSEvent) {
            // SAFETY: forwards the arguments AppKit supplied.
            let _: () = unsafe { msg_send![super(self), willOpenMenu: menu, withEvent: event] };
            for item in menu.itemArray() {
                // SAFETY: NSMenuItem has responded to `identifier` since macOS 10.12.
                let identifier: Option<Retained<NSString>> =
                    unsafe { msg_send![&*item, identifier] };
                let identifier = identifier.map(|id| id.to_string()).unwrap_or_default();
                if REMOVED_MENU_ITEMS.contains(&identifier.as_str()) {
                    menu.removeItem(&item);
                } else if identifier == "WKMenuItemIdentifierOpenLink" {
                    item.setTitle(ns_string!("Open Link in Browser"));
                }
            }
        }

        #[unsafe(method(didCloseMenu:withEvent:))]
        fn did_close_menu(&self, menu: &NSMenu, event: Option<&NSEvent>) {
            self.note_input();
            // SAFETY: forwards the arguments AppKit supplied.
            unsafe { msg_send![super(self), didCloseMenu: menu, withEvent: event] }
        }
    }
);

impl PageView {
    fn new(
        mtm: MainThreadMarker,
        config: &WKWebViewConfiguration,
        ivars: PageViewIvars,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: this is WKWebView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO, configuration: config] }
    }

    fn leave(&self, exit: PageExit) {
        self.ivars().exit.set(exit);
        if let (Some(window), Some(canvas)) = (self.window(), self.ivars().canvas.load()) {
            window.makeFirstResponder(Some(&canvas));
        }
    }

    fn note_input(&self) {
        // why: AppKit may have asked for a neighbouring view without moving there.
        self.ivars().exit.set(PageExit::Other);
        self.ivars().last_input.set(Some(Instant::now()));
    }

    // why: WebKit reports a link that a script clicked the same way as one the user clicked.
    fn has_user_gesture(&self) -> bool {
        self.ivars()
            .last_input
            .get()
            .is_some_and(|at| at.elapsed() < GESTURE_LIFETIME)
    }
}

enum PageSource {
    Html(String),
    Url {
        url: Url,
        authorization: Option<String>,
    },
    RemoteMedia {
        url: Url,
        title: String,
        authorization: Option<String>,
    },
    LocalMedia {
        path: PathBuf,
        title: String,
    },
    Diagram {
        source: String,
        title: String,
        dark: bool,
        colors: DiagramColors,
    },
}

impl PageSource {
    fn new(content: &WebContent, backend: Option<&WebBackend>) -> Result<Self> {
        let parse = |raw: &str| Url::parse(raw).with_context(|| format!("{raw:?} is not a URL"));
        match content {
            WebContent::Html { html } => Ok(Self::Html(html.clone())),
            WebContent::Diagram {
                source,
                title,
                dark,
                colors,
            } => Ok(Self::Diagram {
                source: source.clone(),
                title: title.clone(),
                dark: *dark,
                colors: colors.clone(),
            }),
            WebContent::Url { url, auth } => {
                let url = parse(url)?;
                if !matches!(url.scheme(), "http" | "https") {
                    bail!("a page cannot be loaded from {}: addresses", url.scheme());
                }
                let authorization = authorization(&url, *auth, backend)?;
                Ok(Self::Url { url, authorization })
            }
            WebContent::Media { url, title, auth } => {
                let url = parse(url)?;
                let title = title.clone();
                let authorization = authorization(&url, *auth, backend)?;
                match url.scheme() {
                    "http" | "https" => Ok(Self::RemoteMedia {
                        url,
                        title,
                        authorization,
                    }),
                    "file" => Ok(Self::LocalMedia {
                        path: url
                            .to_file_path()
                            .map_err(|()| anyhow!("{url} is not a path on this Mac"))?,
                        title,
                    }),
                    other => bail!("media cannot be loaded from {other}: addresses"),
                }
            }
        }
    }

    fn address(&self) -> &str {
        match self {
            Self::Url { url, .. } => url.as_str(),
            _ => PAGE_URL,
        }
    }

    fn request(&self) -> Result<Retained<NSURLRequest>> {
        let authorization = match self {
            Self::Url { authorization, .. } => authorization.as_deref(),
            _ => None,
        };
        let request = url_request(self.address())?;
        if let Some(value) = authorization {
            set_header(&request, "Authorization", value);
        }
        Ok(Retained::into_super(request))
    }
}

fn url_request(address: &str) -> Result<Retained<NSMutableURLRequest>> {
    let url = NSURL::URLWithString(&NSString::from_str(address))
        .ok_or_else(|| anyhow!("macOS cannot parse the address {address:?}"))?;
    Ok(NSMutableURLRequest::requestWithURL(&url))
}

fn set_header(request: &NSMutableURLRequest, name: &str, value: &str) {
    request
        .setValue_forHTTPHeaderField(Some(&NSString::from_str(value)), &NSString::from_str(name));
}

enum Transfer {
    Remote {
        task: Retained<SchemeTask>,
        data_task: Retained<NSURLSessionDataTask>,
    },
    Local {
        task: Retained<SchemeTask>,
        file: File,
        remaining: u64,
    },
}

impl Transfer {
    fn task(&self) -> &Retained<SchemeTask> {
        match self {
            Self::Remote { task, .. } | Self::Local { task, .. } => task,
        }
    }
}

struct DelegateIvars {
    surface_id: String,
    on_event: EventSink,
    backend_origin: Option<Url>,
    source: PageSource,
    container: Weak<WebContainer>,
    view: RefCell<Weak<PageView>>,
    session: RefCell<Option<Retained<NSURLSession>>>,
    transfers: RefCell<Vec<Transfer>>,
    has_failed: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RogerPageDelegate"]
    #[ivars = DelegateIvars]
    struct PageDelegate;

    impl PageDelegate {
        #[unsafe(method(pumpLocalFiles))]
        fn pump_local_files_selector(&self) {
            self.pump_local_files();
        }
    }

    unsafe impl NSObjectProtocol for PageDelegate {}

    unsafe impl WKNavigationDelegate for PageDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: plain getters on the live action. A missing target means a new window.
            let (is_download, target_frame) =
                unsafe { (action.shouldPerformDownload(), action.targetFrame()) };
            let is_main_frame =
                target_frame.is_none_or(|frame| unsafe { frame.isMainFrame() });
            let is_allowed = !is_download && self.may_navigate(action, is_main_frame);
            decide.call((if is_allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            navigation: &WKNavigationResponse,
            decide: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            // SAFETY: plain getters on the live response.
            let (can_show, is_main, response) = unsafe {
                (
                    navigation.canShowMIMEType(),
                    navigation.isForMainFrame(),
                    navigation.response(),
                )
            };
            let status = response
                .downcast::<NSHTTPURLResponse>()
                .map_or(200, |http| http.statusCode());
            if is_main && status >= 400 {
                self.fail(format!("The page could not be loaded (HTTP {status})"));
            } else if is_main && !can_show {
                self.fail("The page is a file that cannot be shown".to_string());
            }
            decide.call((if can_show {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            if let Some(container) = self.ivars().container.load() {
                container.reveal();
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            if !self.ivars().has_failed.get() {
                self.emit(WebEventKind::Loaded);
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_early(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.fail_navigation(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.fail_navigation(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn did_crash(&self, _view: &WKWebView) {
            self.fail("The page stopped working".to_string());
        }
    }

    unsafe impl WKUIDelegate for PageDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_window(
            &self,
            _view: &WKWebView,
            _config: &WKWebViewConfiguration,
            _action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            None
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn decide_capture(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _kind: WKMediaCaptureType,
            decide: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }
    }

    unsafe impl WKScriptMessageHandler for PageDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive_message(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            // SAFETY: plain getter, and the bridge script only ever posts strings.
            let body = unsafe { message.body() };
            if let Ok(json) = body.downcast::<NSString>() {
                self.emit(WebEventKind::Message(json.to_string()));
            }
        }
    }

    unsafe impl WKURLSchemeHandler for PageDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_task(&self, _view: &WKWebView, task: &SchemeTask) {
            if let Err(error) = self.serve(task) {
                tracing::warn!("web surface {}: {error:#}", self.ivars().surface_id);
                // SAFETY: the task has just started, so it still accepts a result.
                unsafe { task.didFailWithError(&ns_error(&format!("{error:#}"))) };
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_task(&self, _view: &WKWebView, task: &SchemeTask) {
            let mut transfers = self.ivars().transfers.borrow_mut();
            transfers.retain(|transfer| {
                let is_stopped = std::ptr::eq(&**transfer.task(), task);
                if let (true, Transfer::Remote { data_task, .. }) = (is_stopped, transfer) {
                    data_task.cancel();
                }
                !is_stopped
            });
        }
    }
);

// why: `NSURLSession` requires a delegate that any thread may hold, which the page delegate is not.
struct PageDelegateRef(Weak<PageDelegate>);

// SAFETY: the reference is only followed with a `MainThreadMarker`, and a weak reference may be
// moved and dropped on any thread.
unsafe impl Send for PageDelegateRef {}
// SAFETY: as above.
unsafe impl Sync for PageDelegateRef {}

impl PageDelegateRef {
    fn load(&self, _mtm: MainThreadMarker) -> Option<Retained<PageDelegate>> {
        self.0.load()
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "RogerDownloadDelegate"]
    #[ivars = PageDelegateRef]
    struct DownloadDelegate;

    unsafe impl NSObjectProtocol for DownloadDelegate {}

    unsafe impl NSURLSessionDelegate for DownloadDelegate {}

    unsafe impl NSURLSessionTaskDelegate for DownloadDelegate {
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        fn will_redirect(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionTask,
            _response: &NSHTTPURLResponse,
            request: &NSURLRequest,
            proceed: &block2::DynBlock<dyn Fn(*mut NSURLRequest)>,
        ) {
            let request = match self.page() {
                Some(page) => page.redirected_request(request),
                None => without_authorization(request),
            };
            proceed.call((Retained::as_ptr(&request).cast_mut(),));
        }

        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn did_complete(
            &self,
            _session: &NSURLSession,
            data_task: &NSURLSessionTask,
            error: Option<&NSError>,
        ) {
            let Some(task) = self.page().and_then(|page| page.take_remote(data_task)) else {
                return;
            };
            // SAFETY: the task is still open, because `stop_task` removes the ones WebKit stopped.
            unsafe {
                match error {
                    Some(error) => task.didFailWithError(error),
                    None => task.didFinish(),
                }
            }
        }
    }

    unsafe impl NSURLSessionDataDelegate for DownloadDelegate {
        #[unsafe(method(URLSession:dataTask:didReceiveResponse:completionHandler:))]
        fn did_receive_response(
            &self,
            _session: &NSURLSession,
            data_task: &NSURLSessionDataTask,
            response: &NSURLResponse,
            proceed: &block2::DynBlock<dyn Fn(NSURLSessionResponseDisposition)>,
        ) {
            let Some(task) = self.page().and_then(|page| page.remote(data_task)) else {
                proceed.call((NSURLSessionResponseDisposition::Cancel,));
                return;
            };
            let http = response.downcast_ref::<NSHTTPURLResponse>();
            let status = http.map_or(200, |http| http.statusCode());
            let headers: Vec<(&str, String)> = [
                "Content-Type",
                "Content-Length",
                "Content-Range",
                "Accept-Ranges",
            ]
            .into_iter()
            .filter_map(|name| {
                let value = http?.valueForHTTPHeaderField(&NSString::from_str(name))?;
                Some((name, value.to_string()))
            })
            .collect();
            // SAFETY: the task is still open, because `stop_task` removes the ones WebKit stopped.
            unsafe { task.didReceiveResponse(&http_response(&task, status, &headers)) };
            proceed.call((NSURLSessionResponseDisposition::Allow,));
        }

        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn did_receive_data(
            &self,
            _session: &NSURLSession,
            data_task: &NSURLSessionDataTask,
            data: &NSData,
        ) {
            if let Some(task) = self.page().and_then(|page| page.remote(data_task)) {
                // SAFETY: the task is still open and its response was sent first.
                unsafe { task.didReceiveData(data) };
            }
        }
    }
);

impl DownloadDelegate {
    fn new(page: &PageDelegate) -> Retained<Self> {
        let this = Self::alloc().set_ivars(PageDelegateRef(Weak::from_retained(&page.retain())));
        // SAFETY: init is NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    // why: the session calls back on the main queue, so the marker is always there.
    fn page(&self) -> Option<Retained<PageDelegate>> {
        self.ivars().load(MainThreadMarker::new()?)
    }
}

fn without_authorization(request: &NSURLRequest) -> Retained<NSURLRequest> {
    let request: Retained<NSMutableURLRequest> = request.mutableCopy();
    request.setValue_forHTTPHeaderField(None, ns_string!("Authorization"));
    Retained::into_super(request)
}

impl PageDelegate {
    fn new(mtm: MainThreadMarker, ivars: DelegateIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: init is NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn redirected_request(&self, request: &NSURLRequest) -> Retained<NSURLRequest> {
        let stays_on_backend = request
            .URL()
            .and_then(|url| url.absoluteString())
            .and_then(|url| Url::parse(&url.to_string()).ok())
            .zip(self.ivars().backend_origin.as_ref())
            .is_some_and(|(url, origin)| is_same_origin(&url, origin));
        if stays_on_backend {
            request.retain()
        } else {
            without_authorization(request)
        }
    }

    fn emit(&self, kind: WebEventKind) {
        (self.ivars().on_event)(WebEvent {
            surface_id: self.ivars().surface_id.clone(),
            kind,
        });
    }

    fn fail(&self, reason: String) {
        self.ivars().has_failed.set(true);
        self.emit(WebEventKind::Failed(reason));
    }

    fn fail_navigation(&self, error: &NSError) {
        if !matches!(
            error.code(),
            NS_URL_ERROR_CANCELLED | WEBKIT_ERROR_INTERRUPTED_BY_POLICY
        ) {
            self.fail(error.localizedDescription().to_string());
        }
    }

    fn may_navigate(&self, action: &WKNavigationAction, is_main_frame: bool) -> bool {
        let ivars = self.ivars();
        // SAFETY: plain getter on the live action.
        let request = unsafe { action.request() };
        let Some(target) = request.URL().and_then(|url| url.absoluteString()) else {
            return false;
        };
        let target = target.to_string();
        let has_user_gesture = ivars
            .view
            .borrow()
            .load()
            .is_some_and(|view| view.has_user_gesture());
        let is_initial_load = ivars
            .container
            .load()
            .is_some_and(|container| !container.ivars().has_content.get());
        let decision = decide_navigation(
            FrameNavigation {
                target: &target,
                content: ivars.source.address(),
                is_main_frame,
                is_initial_load,
                has_user_gesture,
            },
            ivars.backend_origin.as_ref(),
        );
        if decision == NavigationDecision::OpenExternal {
            if let Err(error) = open_external(&target) {
                tracing::warn!("web surface {}: {error:#}", ivars.surface_id);
            }
        }
        decision == NavigationDecision::Allow
    }

    fn serve(&self, task: &SchemeTask) -> Result<()> {
        // SAFETY: plain getter on the live task.
        let request = unsafe { task.request() };
        let address = request
            .URL()
            .and_then(|url| url.absoluteString())
            .map(|url| url.to_string())
            .unwrap_or_default();
        let address = address.split('#').next().unwrap_or_default();
        match (&self.ivars().source, address) {
            (PageSource::Html(html), PAGE_URL) => respond_with_page(task, html, HTML_CSP),
            (
                PageSource::Diagram {
                    source,
                    title,
                    dark,
                    colors,
                },
                PAGE_URL,
            ) => respond_with_page(
                task,
                &diagram_page(title, source, *dark, colors),
                DIAGRAM_CSP,
            ),
            (
                PageSource::RemoteMedia { title, .. } | PageSource::LocalMedia { title, .. },
                PAGE_URL,
            ) => respond_with_page(task, &player_page(title, MEDIA_URL), PLAYER_CSP),
            (
                PageSource::RemoteMedia {
                    url, authorization, ..
                },
                MEDIA_URL,
            ) => self.start_download(task, &request, url, authorization.as_deref())?,
            (PageSource::LocalMedia { path, .. }, MEDIA_URL) => {
                self.start_file(task, &request, path)?;
            }
            _ => bail!("nothing is served at {address}"),
        }
        Ok(())
    }

    fn start_download(
        &self,
        task: &SchemeTask,
        request: &NSURLRequest,
        url: &Url,
        authorization: Option<&str>,
    ) -> Result<()> {
        let outgoing = url_request(url.as_str())?;
        if let Some(range) = request.valueForHTTPHeaderField(ns_string!("Range")) {
            set_header(&outgoing, "Range", &range.to_string());
        }
        if let Some(value) = authorization {
            set_header(&outgoing, "Authorization", value);
        }
        let data_task = self.session().dataTaskWithRequest(&outgoing);
        self.ivars().transfers.borrow_mut().push(Transfer::Remote {
            task: task.retain(),
            data_task: data_task.clone(),
        });
        data_task.resume();
        Ok(())
    }

    fn start_file(&self, task: &SchemeTask, request: &NSURLRequest, path: &PathBuf) -> Result<()> {
        let mut file =
            File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        let len = file
            .metadata()
            .with_context(|| format!("failed to read {}", path.display()))?
            .len();
        let range_header = request
            .valueForHTTPHeaderField(ns_string!("Range"))
            .map(|range| range.to_string());
        let Some(range) = requested_range(range_header.as_deref(), len) else {
            let headers = [("Content-Range", format!("bytes */{len}"))];
            // SAFETY: the task has just started, so it still accepts a result.
            unsafe {
                task.didReceiveResponse(&http_response(task, 416, &headers));
                task.didFinish();
            }
            return Ok(());
        };
        file.seek(SeekFrom::Start(range.start))
            .with_context(|| format!("failed to read {}", path.display()))?;
        let remaining = range.end - range.start;
        let mut headers = vec![
            (
                "Content-Type",
                media_mime(&path.to_string_lossy()).to_string(),
            ),
            ("Content-Length", remaining.to_string()),
            ("Accept-Ranges", "bytes".to_string()),
        ];
        let status = if range_header.is_some() {
            let last = range.end - 1;
            headers.push((
                "Content-Range",
                format!("bytes {}-{last}/{len}", range.start),
            ));
            206
        } else {
            200
        };
        // SAFETY: the task has just started, so it still accepts a response.
        unsafe { task.didReceiveResponse(&http_response(task, status, &headers)) };
        self.ivars().transfers.borrow_mut().push(Transfer::Local {
            task: task.retain(),
            file,
            remaining,
        });
        self.schedule_pump();
        Ok(())
    }

    // why: a recording can be hundreds of megabytes, so it is read in pieces between other events.
    fn schedule_pump(&self) {
        // SAFETY: the selector is declared above and takes no argument.
        unsafe {
            self.performSelector_withObject_afterDelay(sel!(pumpLocalFiles), None, 0.0);
        }
    }

    fn pump_local_files(&self) {
        let mut transfers = std::mem::take(&mut *self.ivars().transfers.borrow_mut());
        transfers.retain_mut(|transfer| match transfer {
            Transfer::Local {
                task,
                file,
                remaining,
            } => match read_chunk(file, *remaining) {
                Ok(chunk) => {
                    *remaining -= chunk.len() as u64;
                    // SAFETY: the task is open, because `stop_task` removes the ones WebKit stopped.
                    unsafe {
                        task.didReceiveData(&NSData::with_bytes(&chunk));
                        if *remaining == 0 {
                            task.didFinish();
                        }
                    }
                    *remaining > 0
                }
                Err(error) => {
                    // SAFETY: as above.
                    unsafe { task.didFailWithError(&ns_error(&error.to_string())) };
                    false
                }
            },
            Transfer::Remote { .. } => true,
        });
        let has_local = transfers
            .iter()
            .any(|t| matches!(t, Transfer::Local { .. }));
        self.ivars().transfers.borrow_mut().append(&mut transfers);
        if has_local {
            self.schedule_pump();
        }
    }

    fn session(&self) -> Retained<NSURLSession> {
        self.ivars()
            .session
            .borrow_mut()
            .get_or_insert_with(|| {
                // SAFETY: the main queue keeps every callback on the thread this object lives on.
                unsafe {
                    NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
                        &NSURLSessionConfiguration::ephemeralSessionConfiguration(),
                        Some(ProtocolObject::from_ref(&*DownloadDelegate::new(self))),
                        Some(&NSOperationQueue::mainQueue()),
                    )
                }
            })
            .clone()
    }

    fn remote(&self, data_task: &NSURLSessionTask) -> Option<Retained<SchemeTask>> {
        self.ivars()
            .transfers
            .borrow()
            .iter()
            .find_map(|transfer| match transfer {
                Transfer::Remote {
                    task,
                    data_task: own,
                } if own.taskIdentifier() == data_task.taskIdentifier() => Some(task.clone()),
                _ => None,
            })
    }

    fn take_remote(&self, data_task: &NSURLSessionTask) -> Option<Retained<SchemeTask>> {
        let task = self.remote(data_task)?;
        self.ivars()
            .transfers
            .borrow_mut()
            .retain(|transfer| !std::ptr::eq(&**transfer.task(), &*task));
        Some(task)
    }

    fn cancel_transfers(&self) {
        self.ivars().transfers.borrow_mut().clear();
        // why: a session keeps its delegate alive until it is told to stop.
        if let Some(session) = self.ivars().session.borrow_mut().take() {
            session.invalidateAndCancel();
        }
    }
}

fn read_chunk(file: &mut File, remaining: u64) -> std::io::Result<Vec<u8>> {
    let mut chunk = vec![0; remaining.min(FILE_CHUNK_BYTES) as usize];
    file.read_exact(&mut chunk)?;
    Ok(chunk)
}

fn respond_with_page(task: &SchemeTask, html: &str, csp: &str) {
    let headers = [
        ("Content-Type", "text/html; charset=utf-8".to_string()),
        ("Content-Security-Policy", csp.to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
        ("Cache-Control", "no-store".to_string()),
    ];
    // SAFETY: the task has just started, and these are the calls it requires, in order.
    unsafe {
        task.didReceiveResponse(&http_response(task, 200, &headers));
        task.didReceiveData(&NSData::with_bytes(html.as_bytes()));
        task.didFinish();
    }
}

fn http_response(
    task: &SchemeTask,
    status: isize,
    headers: &[(&str, String)],
) -> Retained<NSHTTPURLResponse> {
    // SAFETY: plain getter on the live task.
    let url = unsafe { task.request() }
        .URL()
        .expect("WebKit starts scheme tasks with an address");
    let (names, values): (Vec<_>, Vec<_>) = headers
        .iter()
        .map(|(name, value)| (NSString::from_str(name), NSString::from_str(value)))
        .unzip();
    let names: Vec<&NSString> = names.iter().map(|name| &**name).collect();
    NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        &url,
        status,
        Some(ns_string!("HTTP/1.1")),
        Some(&NSDictionary::from_retained_objects(&names, &values)),
    )
    .expect("a status and string headers always make a response")
}

fn ns_error(message: &str) -> Retained<NSError> {
    let value: Retained<AnyObject> =
        Retained::into_super(Retained::into_super(NSString::from_str(message)));
    // SAFETY: the key is NSLocalizedDescriptionKey, whose value is a string.
    unsafe {
        NSError::errorWithDomain_code_userInfo(
            ns_string!("com.roger.desktop"),
            1,
            Some(&NSDictionary::from_retained_objects(
                &[ns_string!("NSLocalizedDescription")],
                &[value],
            )),
        )
    }
}
