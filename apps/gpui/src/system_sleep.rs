//! macOS system-sleep notification.
//!
//! The observer lives for the lifetime of the process and suspends the transcription core when
//! the machine is about to sleep. The callback is invoked on the workspace notification thread,
//! so it only hands the work to the application-owned tokio runtime.

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::RefCell, ptr::NonNull};

    use block2::RcBlock;
    use objc2::{
        rc::Retained,
        runtime::{AnyObject, ProtocolObject},
    };
    use objc2_app_kit::{NSWorkspace, NSWorkspaceWillSleepNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};

    use reco_core::ApplicationCore;

    thread_local! {
        static SLEEP_OBSERVER: RefCell<Option<WorkspaceSleepObserver>> = const { RefCell::new(None) };
    }

    struct WorkspaceSleepObserver {
        center: Retained<NSNotificationCenter>,
        token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl Drop for WorkspaceSleepObserver {
        fn drop(&mut self) {
            let token =
                <ProtocolObject<dyn NSObjectProtocol> as AsRef<AnyObject>>::as_ref(&self.token);
            // SAFETY: The token was returned by this notification center and remains retained.
            unsafe { self.center.removeObserver(token) };
        }
    }

    pub fn install(core: ApplicationCore, runtime: tokio::runtime::Handle) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            let core = core.clone();
            runtime.spawn(async move {
                if let Err(error) = core.suspend().await {
                    eprintln!("failed to suspend transcription: {error}");
                }
            });
        });
        // SAFETY: AppKit supplies this notification and callback argument.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceWillSleepNotification),
                None,
                None,
                &block,
            )
        };
        SLEEP_OBSERVER.with(|slot| {
            *slot.borrow_mut() = Some(WorkspaceSleepObserver { center, token });
        });
    }
}

#[cfg(target_os = "macos")]
pub use macos::install;

#[cfg(not(target_os = "macos"))]
pub fn install(_core: reco_core::ApplicationCore, _runtime: tokio::runtime::Handle) {}
