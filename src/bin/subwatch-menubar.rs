#[cfg(target_os = "macos")]
mod macos {
    use std::cell::{Cell, RefCell};
    use std::ffi::OsString;
    use std::sync::Arc;

    use chrono::Utc;
    use dispatch2::{DispatchQueue, MainThreadBound};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
    };
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSMenu, NSMenuItem,
        NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
    };
    use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSString, NSTimer};
    use subwatch::presentation::{snapshot_lines_at, status_title};
    use subwatch::refresh::{refresh_with_commands, resolve_command};
    use subwatch::{Cache, ProviderErrors, QuotaSnapshot, RefreshResult, State};

    struct AppDelegateIvars {
        status_item: RefCell<Option<Retained<NSStatusItem>>>,
        menu: RefCell<Option<Retained<NSMenu>>>,
        timer: RefCell<Option<Retained<NSTimer>>>,
        result: RefCell<RefreshResult>,
        refreshing: Cell<bool>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = AppDelegateIvars]
        struct AppDelegate;

        impl AppDelegate {
            #[unsafe(method(refresh:))]
            fn refresh(&self, _sender: Option<&AnyObject>) {
                self.start_refresh();
            }

            #[unsafe(method(quit:))]
            fn quit(&self, sender: Option<&AnyObject>) {
                NSApplication::sharedApplication(self.mtm()).terminate(sender);
            }
        }

        unsafe impl NSObjectProtocol for AppDelegate {}

        unsafe impl NSApplicationDelegate for AppDelegate {
            #[allow(non_snake_case)]
            #[unsafe(method(applicationDidFinishLaunching:))]
            fn applicationDidFinishLaunching(&self, _notification: &NSNotification) {
                self.install_ui();
                self.start_refresh();
            }
        }
    );

    impl AppDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let initial = initial_result();
            let this = mtm.alloc::<Self>().set_ivars(AppDelegateIvars {
                status_item: RefCell::new(None),
                menu: RefCell::new(None),
                timer: RefCell::new(None),
                result: RefCell::new(initial),
                refreshing: Cell::new(false),
            });
            unsafe { msg_send![super(this), init] }
        }

        fn install_ui(&self) {
            let mtm = self.mtm();
            let status_item =
                NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
            let menu = NSMenu::new(mtm);
            menu.setAutoenablesItems(false);
            status_item.setMenu(Some(&menu));

            let timer = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                    5.0 * 60.0,
                    self,
                    sel!(refresh:),
                    None,
                    true,
                )
            };
            timer.setTolerance(15.0);

            self.ivars().status_item.replace(Some(status_item));
            self.ivars().menu.replace(Some(menu));
            self.ivars().timer.replace(Some(timer));
            self.render();
        }

        fn start_refresh(&self) {
            if self.ivars().refreshing.replace(true) {
                return;
            }
            self.render();

            let delegate = Arc::new(MainThreadBound::new(self.retain(), self.mtm()));
            std::thread::spawn(move || {
                let result = refresh_result();
                DispatchQueue::main().exec_async(move || {
                    let mtm = MainThreadMarker::new().expect("main queue must run on main thread");
                    delegate.get(mtm).finish_refresh(result);
                });
            });
        }

        fn finish_refresh(&self, result: RefreshResult) {
            self.ivars().result.replace(result);
            self.ivars().refreshing.set(false);
            self.render();
        }

        fn render(&self) {
            let ivars = self.ivars();
            let result = ivars.result.borrow();
            let Some(status_item) = ivars.status_item.borrow().as_ref().cloned() else {
                return;
            };
            let Some(menu) = ivars.menu.borrow().as_ref().cloned() else {
                return;
            };

            if let Some(button) = status_item.button(self.mtm()) {
                button.setTitle(&NSString::from_str(&status_title(&result.state)));
            }

            menu.removeAllItems();
            add_provider(
                &menu,
                "Claude",
                result.state.claude.as_ref(),
                result.errors.claude.as_deref(),
                self.mtm(),
            );
            menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
            add_provider(
                &menu,
                "Codex",
                result.state.codex.as_ref(),
                result.errors.codex.as_deref(),
                self.mtm(),
            );
            menu.addItem(&NSMenuItem::separatorItem(self.mtm()));

            let refresh = action_item(
                if ivars.refreshing.get() {
                    "Refreshing..."
                } else {
                    "Refresh Now"
                },
                sel!(refresh:),
                self,
                self.mtm(),
            );
            refresh.setEnabled(!ivars.refreshing.get());
            menu.addItem(&refresh);

            let quit = action_item("Quit Subwatch", sel!(quit:), self, self.mtm());
            menu.addItem(&quit);
        }
    }

    fn add_provider(
        menu: &NSMenu,
        name: &str,
        snapshot: Option<&QuotaSnapshot>,
        error: Option<&str>,
        mtm: MainThreadMarker,
    ) {
        menu.addItem(&info_item(name, mtm));
        match snapshot {
            Some(snapshot) => {
                for line in snapshot_lines_at(snapshot, Utc::now()).into_iter().skip(1) {
                    menu.addItem(&info_item(&format!("  {line}"), mtm));
                }
            }
            None => menu.addItem(&info_item("  No usage data", mtm)),
        }
        if let Some(error) = error {
            menu.addItem(&info_item(
                &format!("  Refresh failed: {}", single_line(error)),
                mtm,
            ));
        }
    }

    fn info_item(title: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(title));
        item
    }

    fn action_item(
        title: &str,
        action: objc2::runtime::Sel,
        target: &AppDelegate,
        mtm: MainThreadMarker,
    ) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(title));
        unsafe {
            item.setTarget(Some(target));
            item.setAction(Some(action));
        }
        item
    }

    fn single_line(value: &str) -> String {
        value
            .lines()
            .next()
            .unwrap_or(value)
            .chars()
            .take(120)
            .collect()
    }

    fn initial_result() -> RefreshResult {
        match Cache::discover().and_then(|cache| cache.load()) {
            Ok(state) => RefreshResult {
                state,
                errors: ProviderErrors::default(),
            },
            Err(error) => {
                let message = error.to_string();
                RefreshResult {
                    state: State::default(),
                    errors: ProviderErrors {
                        claude: Some(message.clone()),
                        codex: Some(message),
                    },
                }
            }
        }
    }

    fn refresh_result() -> RefreshResult {
        let Ok(cache) = Cache::discover() else {
            return initial_result();
        };
        let claude = resolve_command("claude")
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from("claude"));
        let codex = resolve_command("codex")
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from("codex"));
        refresh_with_commands(&cache, &claude, &codex)
    }

    pub fn run() {
        let mtm = MainThreadMarker::new().expect("AppKit must start on main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let delegate = AppDelegate::new(mtm);
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        app.run();
        drop(delegate);
    }
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("subwatch-menubar is only available on macOS");
}
