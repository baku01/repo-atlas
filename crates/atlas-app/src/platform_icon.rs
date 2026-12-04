//! Platform app icon and macOS bundle/Spotlight integration.
//!
//! On macOS:
//! 1. Sets `[NSApplication sharedApplication].applicationIconImage` at runtime from the
//!    embedded 512px PNG, so the Dock and Cmd+Tab switcher always display the current rounded
//!    icon even during local runs or after an in-place self-update.
//! 2. When running from a `.app` bundle, keeps `Contents/Resources/AppIcon.icns`,
//!    `Contents/PkgInfo`, and `Contents/Info.plist` synced with the running binary (leaving
//!    Developer-ID-signed bundles untouched), re-signs ad-hoc if needed, and triggers
//!    LaunchServices (`lsregister -f -R`) + Spotlight (`mdimport`) so Repo Atlas always
//!    appears in Spotlight search.

pub fn init() {
    #[cfg(target_os = "macos")]
    {
        macos::set_dock_icon();
        macos::sync_bundle_and_spotlight();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const ICON_PNG: &[u8] = include_bytes!("../../../packaging/macos/AppIcon512.png");
    const ICON_ICNS: &[u8] = include_bytes!("../../../packaging/macos/AppIcon.icns");
    const INFO_PLIST_TEMPLATE: &str = include_str!("../../../packaging/macos/Info.plist.in");
    const PKG_INFO: &[u8] = b"APPL????";

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    /// Sets `[NSApplication sharedApplication].applicationIconImage` on the main thread.
    pub fn set_dock_icon() {
        unsafe {
            let msg_0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_1: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_void_1: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_data: extern "C" fn(
                *mut c_void,
                *mut c_void,
                *const c_void,
                usize,
            ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
            let msg_void_0: extern "C" fn(*mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const c_void);

            let ns_app_cls = objc_getClass(c"NSApplication".as_ptr());
            let ns_data_cls = objc_getClass(c"NSData".as_ptr());
            let ns_image_cls = objc_getClass(c"NSImage".as_ptr());
            if ns_app_cls.is_null() || ns_data_cls.is_null() || ns_image_cls.is_null() {
                return;
            }

            let app = msg_0(ns_app_cls, sel_registerName(c"sharedApplication".as_ptr()));
            if app.is_null() {
                return;
            }

            let data = msg_data(
                ns_data_cls,
                sel_registerName(c"dataWithBytes:length:".as_ptr()),
                ICON_PNG.as_ptr().cast(),
                ICON_PNG.len(),
            );
            if data.is_null() {
                return;
            }

            let image_alloc = msg_0(ns_image_cls, sel_registerName(c"alloc".as_ptr()));
            let image = msg_1(
                image_alloc,
                sel_registerName(c"initWithData:".as_ptr()),
                data,
            );
            if image.is_null() {
                return;
            }

            msg_void_1(
                app,
                sel_registerName(c"setApplicationIconImage:".as_ptr()),
                image,
            );
            msg_void_0(image, sel_registerName(c"release".as_ptr()));
        }
    }

    fn app_bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let macos_dir = exe.parent()?;
        if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
            return None;
        }
        let contents = macos_dir.parent()?;
        if contents.file_name().and_then(|n| n.to_str()) != Some("Contents") {
            return None;
        }
        let bundle = contents.parent()?;
        if bundle.extension().and_then(|e| e.to_str()) != Some("app") {
            return None;
        }
        if bundle.to_string_lossy().contains("/AppTranslocation/") {
            return None;
        }
        Some(bundle.to_path_buf())
    }

    fn has_developer_signature(bundle: &Path) -> bool {
        Command::new("codesign")
            .args(["-dv", "--verbose=2"])
            .arg(bundle)
            .output()
            .ok()
            .is_some_and(|out| {
                let stderr = String::from_utf8_lossy(&out.stderr);
                stderr.contains("Authority=")
            })
    }

    /// Ensures the enclosing `.app` bundle (if any) has up-to-date metadata/icon and is
    /// registered with LaunchServices and Spotlight. Runs on a background thread.
    pub fn sync_bundle_and_spotlight() {
        std::thread::spawn(|| {
            let Some(bundle) = app_bundle() else {
                return;
            };
            let version = env!("CARGO_PKG_VERSION");

            if has_developer_signature(&bundle) {
                if should_reindex(version, &bundle) {
                    register_and_index(&bundle);
                    record_indexed(version, &bundle);
                }
                return;
            }

            let contents = bundle.join("Contents");
            let resources = contents.join("Resources");
            let icns_path = resources.join("AppIcon.icns");
            let plist_path = contents.join("Info.plist");
            let pkg_info_path = contents.join("PkgInfo");
            let expected_plist = INFO_PLIST_TEMPLATE.replace("@VERSION@", version);

            let mut changed = false;
            if std::fs::read(&icns_path).ok().as_deref() != Some(ICON_ICNS)
                && std::fs::create_dir_all(&resources).is_ok()
                && std::fs::write(&icns_path, ICON_ICNS).is_ok()
            {
                changed = true;
            }
            if std::fs::read(&pkg_info_path).ok().as_deref() != Some(PKG_INFO)
                && std::fs::write(&pkg_info_path, PKG_INFO).is_ok()
            {
                changed = true;
            }
            if std::fs::read_to_string(&plist_path).ok().as_deref() != Some(expected_plist.as_str())
                && std::fs::write(&plist_path, &expected_plist).is_ok()
            {
                changed = true;
            }

            if changed {
                let _ = Command::new("codesign")
                    .args(["--force", "--sign", "-"])
                    .arg(&bundle)
                    .status();
                let _ = Command::new("touch").arg(&bundle).status();
            }

            if changed || should_reindex(version, &bundle) {
                register_and_index(&bundle);
                record_indexed(version, &bundle);
            }
        });
    }

    fn stamp_path() -> PathBuf {
        atlas_core::settings::config_dir().join("spotlight_indexed.txt")
    }

    fn stamp_value(version: &str, bundle: &Path) -> String {
        format!("{version}\n{}", bundle.display())
    }

    fn should_reindex(version: &str, bundle: &Path) -> bool {
        std::fs::read_to_string(stamp_path()).ok().as_deref()
            != Some(stamp_value(version, bundle).as_str())
    }

    fn record_indexed(version: &str, bundle: &Path) {
        let path = stamp_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, stamp_value(version, bundle));
    }

    fn register_and_index(bundle: &Path) {
        let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        let _ = Command::new(lsregister)
            .args(["-f", "-R"])
            .arg(bundle)
            .status();
        let _ = Command::new("mdimport").arg(bundle).status();
    }
}
