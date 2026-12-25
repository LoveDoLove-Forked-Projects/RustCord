//! The picked app icon (Settings → Appearance → App Icon) where the desktop
//! shows RustCord by itself, not by its window:
//!
//! - **Windows:** RustCord's shortcuts, on the desktop, in the Start menu and
//!   pinned to the taskbar. A pinned button shows its shortcut's icon even
//!   while RustCord runs, whatever icon the window has.
//! - **Linux:** `rustcord` in your own icon theme folder, the name RustCord's
//!   app menu entry gives its icon. The dock and the app menu look there first.
//! - **macOS:** nothing. An app's own icon is part of its signed bundle; the
//!   Dock's while RustCord runs is `tray::set_app_icon`'s.
//!
//! The installers put the usual icon back with every update, so this is done
//! at each start too, while another icon than the default one is picked. What
//! already is as it should be isn't written again.

use crate::ui::app_icon::AppIconSpec;
use std::sync::Mutex;

/// Shows `icon` there from now on. On a thread of its own: this reads and
/// writes files.
pub fn apply(icon: &'static AppIconSpec) {
    // A test window beside the RustCord in use leaves that one's icon alone.
    if cfg!(not(any(windows, target_os = "linux"))) || std::env::var_os("RUSTCORD_KEEP_OTHERS").is_some() {
        return;
    }
    // Picked quickly one after the other: whichever thread comes last does the last one.
    static WANTED: Mutex<Option<&'static AppIconSpec>> = Mutex::new(None);
    static WORKING: Mutex<()> = Mutex::new(());
    if let Ok(mut wanted) = WANTED.lock() {
        *wanted = Some(icon);
    }
    let work = || {
        let _one_at_a_time = WORKING.lock();
        let wanted = WANTED.lock().ok().and_then(|mut w| w.take());
        if let Some(icon) = wanted {
            show(icon);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("app-icon".into()).spawn(work) {
        log::warn!("app icon: couldn't start a thread ({e})");
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn show(_: &'static AppIconSpec) {}

#[cfg(windows)]
fn show(icon: &'static AppIconSpec) {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    let Ok(exe) = std::env::current_exe() else { return };
    // SAFETY: COM is started and ended on this thread, around the calls that
    // use it; the notification has no item lists.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut changed = 0;
        for link in shortcuts::of_rustcord() {
            match shortcuts::set_icon(&link, &exe, icon.shortcut_index()) {
                Ok(true) => changed += 1,
                Ok(false) => {}
                Err(e) => log::warn!("app icon: a shortcut keeps its icon ({e})"),
            }
        }
        if changed > 0 {
            log::info!("app icon: {} is on {changed} shortcuts now", icon.id);
            // The taskbar only looks at a pinned shortcut's icon again when told that icons changed.
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        if started {
            CoUninitialize();
        }
    }
}

#[cfg(windows)]
mod shortcuts {
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, Result, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READWRITE};
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserPinned, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};

    /// The shortcuts named after RustCord where its installer and Windows
    /// ("Pin to taskbar") put them: your own ones, never another user's.
    pub(super) fn of_rustcord() -> Vec<PathBuf> {
        let folder = |id| {
            // SAFETY: the path Windows returns is read, then freed as documented.
            unsafe {
                let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
                let text = path.to_string().ok();
                CoTaskMemFree(Some(path.0.cast_const().cast()));
                text.map(PathBuf::from)
            }
        };
        let pinned = folder(&FOLDERID_UserPinned);
        [folder(&FOLDERID_Programs), folder(&FOLDERID_Desktop), pinned.as_ref().map(|p| p.join("TaskBar")), pinned.map(|p| p.join("StartMenu"))]
            .into_iter()
            .flatten()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|entries| entries.flatten())
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                name.starts_with("rustcord") && name.ends_with(".lnk")
            })
            .collect()
    }

    /// Gives the shortcut `link` icon `index` of `exe`, if `exe` is what it
    /// starts. Whether it had another one; the rest of it stays as it is.
    pub(super) fn set_icon(link: &Path, exe: &Path, index: i32) -> Result<bool> {
        let text = |buf: &[u16]| PathBuf::from(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]));
        let same = |a: &Path, b: &Path| a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
        // SAFETY: plain COM calls with NUL-terminated strings and buffers of the lengths passed.
        unsafe {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = shortcut.cast()?;
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READWRITE)?;
            let mut buf = [0u16; 1024];
            shortcut.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            if !same(&text(&buf), exe) {
                return Ok(false);
            }
            let mut now = 0;
            buf = [0; 1024];
            shortcut.GetIconLocation(&mut buf, &mut now)?;
            if now == index && same(&text(&buf), exe) {
                return Ok(false);
            }
            shortcut.SetIconLocation(&HSTRING::from(exe.as_os_str()), index)?;
            file.Save(None, true)?;
            Ok(true)
        }
    }
}

#[cfg(target_os = "linux")]
fn show(icon: &'static AppIconSpec) {
    // (A Flatpak's icon comes with the Flatpak, and the desktop doesn't look in its folders.)
    if std::path::Path::new("/.flatpak-info").exists() {
        return;
    }
    let Some(data) = directories::BaseDirs::new().map(|d| d.data_dir().to_path_buf()) else { return };
    // Put there by install.sh, the usual icon belongs there; else another package's
    // copy of it, elsewhere, is found again once RustCord's own is gone.
    let installed = crate::updater::linux_install_record().is_some_and(|r| r.exists());
    let picture = (!icon.is_default() || installed).then_some(icon.bytes);
    match set_theme_icon(&data.join("icons").join("hicolor"), picture) {
        Ok(false) => {}
        Ok(true) => {
            log::info!("app icon: {} is in the icon theme now", icon.id);
            // KDE's desktop keeps the icons it has loaded until this signal; the others see the folder's new time.
            let told = zbus::blocking::Connection::session().and_then(|bus| bus.emit_signal(None::<&str>, "/KIconLoader", "org.kde.KIconLoader", "iconChanged", &(0i32,)));
            if let Err(e) = told {
                log::info!("app icon: the desktop wasn't told ({e})");
            }
        }
        Err(e) => log::warn!("app icon: couldn't write it to the icon theme ({e})"),
    }
}

/// Makes `picture` the icon `rustcord` of the icon theme folder `theme`, or
/// with none takes RustCord's away. Whether anything changed.
#[cfg(any(target_os = "linux", test))]
fn set_theme_icon(theme: &std::path::Path, picture: Option<&[u8]>) -> std::io::Result<bool> {
    let dir = theme.join("256x256").join("apps");
    let file = dir.join("rustcord.png");
    let now = std::fs::read(&file).ok();
    if now.as_deref() == picture {
        return Ok(false);
    }
    match picture {
        Some(picture) => {
            std::fs::create_dir_all(&dir)?;
            // Beside it first, so that nobody ever reads half a picture.
            let new = dir.join(".rustcord.png.new");
            std::fs::write(&new, picture)?;
            std::fs::rename(&new, &file)?;
        }
        None => std::fs::remove_file(&file)?,
    }
    // The icon theme's rules: whoever changes an icon gives the theme's folder a new time.
    #[cfg(target_os = "linux")]
    std::fs::File::open(theme)?.set_modified(std::time::SystemTime::now())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_theme_gets_the_picked_icon_and_loses_it_again() {
        let theme = std::env::temp_dir().join(format!("rustcord-icon-theme-{}", std::process::id()));
        let file = theme.join("256x256").join("apps").join("rustcord.png");
        let set = |picture: Option<&[u8]>| super::set_theme_icon(&theme, picture).expect("written");
        assert!(!set(None), "nothing there, nothing to take away");
        assert!(set(Some(b"one")));
        assert!(!set(Some(b"one")), "already there");
        assert!(set(Some(b"two")));
        assert_eq!(std::fs::read(&file).expect("there"), b"two");
        assert!(set(None));
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&theme);
    }

    #[cfg(windows)]
    #[test]
    fn a_shortcut_of_rustcord_gets_the_picked_icon() {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let dir = std::env::temp_dir().join(format!("rustcord-shortcut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let (link, exe) = (dir.join("RustCord.lnk"), std::env::current_exe().expect("this test"));
        // SAFETY: COM on this test's own thread, a shortcut in its own folder.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let made: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).expect("a shortcut");
            made.SetPath(&HSTRING::from(exe.as_os_str())).expect("a target");
            made.SetArguments(&HSTRING::from("--kept")).expect("arguments");
            made.cast::<IPersistFile>().expect("a file").Save(&HSTRING::from(link.as_os_str()), true).expect("saved");
        }
        let set = |exe: &std::path::Path, index| super::shortcuts::set_icon(&link, exe, index).expect("read");
        assert!(set(&exe, -101));
        assert!(!set(&exe, -101), "already has it");
        assert!(set(&exe, 0));
        assert!(!set(&dir.join("another.exe"), -101), "not that program's shortcut");
        // SAFETY: as above.
        unsafe {
            let file: IPersistFile = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).expect("a shortcut");
            file.Load(&HSTRING::from(link.as_os_str()), Default::default()).expect("read");
            let mut buf = [0u16; 64];
            file.cast::<IShellLinkW>().expect("a shortcut").GetArguments(&mut buf).expect("arguments");
            assert!(String::from_utf16_lossy(&buf).starts_with("--kept"), "the rest of it stays");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
