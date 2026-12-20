//! App discovery through the shell's Apps folder (`shell:AppsFolder`).
//!
//! This is the list the Start menu itself shows: classic desktop apps and
//! packaged (Store/MSIX) apps alike, each with a stable parsing name that
//! `shell:AppsFolder\<id>` launches. No PowerShell, no shortcut parsing.

use std::ffi::c_void;

use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItemImageFactory,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, SIIGBF_ICONONLY,
};

/// One launchable Start-menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    /// Apps-folder parsing name, e.g. `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`.
    pub id: String,
    pub name: String,
}

/// Top-down premultiplied RGBA. The worker fills Slint's buffer directly
/// so the UI thread can take ownership without copying the pixels.
pub type IconPixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

/// Start-menu folders also hold uninstallers, help files and web links.
/// None of those are apps.
pub fn is_app_entry(id: &str, name: &str) -> bool {
    let name_lower = name.trim().to_lowercase();
    if name_lower.is_empty()
        || name_lower.starts_with("uninstall")
        || name_lower.contains(" uninstall")
    {
        return false;
    }
    let id_lower = id.to_lowercase();
    if id_lower.starts_with("http://") || id_lower.starts_with("https://") {
        return false;
    }
    const NON_APPS: &[&str] = &[
        ".url", ".htm", ".html", ".pdf", ".txt", ".chm", ".rtf", ".ini", ".md", ".log", ".hlp",
    ];
    !NON_APPS.iter().any(|ext| id_lower.ends_with(ext))
}

/// Initialises COM for the calling worker thread (single-threaded apartment,
/// which the shell's folder and image APIs expect).
pub fn init_com_for_thread() {
    // SAFETY: called once at the start of a worker thread that we own.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: the returned string is CoTaskMem-allocated and freed here.
    unsafe {
        let raw: PWSTR = item.GetDisplayName(kind).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        text
    }
}

/// Lists every launchable app. Call from a thread that ran [`init_com_for_thread`].
pub fn enumerate() -> Result<Vec<AppEntry>, String> {
    // SAFETY: standard shell enumeration; every COM pointer is reference-counted.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            .map_err(|e| e.to_string())?;
        let items: IEnumShellItems = folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| e.to_string())?;
        let mut apps = Vec::new();
        let mut seen = std::collections::HashSet::new();
        loop {
            let mut batch: [Option<IShellItem>; 32] = Default::default();
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            for item in batch.iter().take(fetched as usize).flatten() {
                let (Some(id), Some(name)) = (
                    display_name(item, SIGDN_PARENTRELATIVEPARSING),
                    display_name(item, SIGDN_NORMALDISPLAY),
                ) else {
                    continue;
                };
                if is_app_entry(&id, &name) && seen.insert(id.to_lowercase()) {
                    apps.push(AppEntry { id, name });
                }
            }
        }
        Ok(apps)
    }
}

/// Renders an app's icon at `size`×`size` pixels. Call from a COM-initialised thread.
pub fn icon(app_id: &str, size: u32) -> Option<IconPixels> {
    let path = HSTRING::from(format!("shell:AppsFolder\\{app_id}"));
    // SAFETY: the bitmap is owned here and deleted before returning; the DIB
    // buffer is sized exactly for the requested 32-bit top-down copy.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&path, None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let side = size as i32;
        let bitmap = factory
            .GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY)
            .ok()?;
        let object = HGDIOBJ(bitmap.0);
        let mut info = BITMAP::default();
        let read = GetObjectW(
            object,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut info as *mut BITMAP as *mut c_void),
        );
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        let mut pixels = IconPixels::new(width.max(0) as u32, height.max(0) as u32);
        let rgba = pixels.make_mut_bytes();
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = GetDC(None);
        let lines = if read == 0 || width <= 0 || height <= 0 {
            0
        } else {
            GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(rgba.as_mut_ptr() as *mut c_void),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        ReleaseDC(None, dc);
        let _ = DeleteObject(object);
        if lines == 0 {
            return None;
        }
        bgra_to_rgba(rgba);
        make_valid_premultiplied(rgba);
        Some(pixels)
    }
}

/// Swaps blue and red in place. The shell hands back premultiplied BGRA.
fn bgra_to_rgba(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

/// Icons without an alpha channel come back with alpha 0 everywhere, and some
/// with colour values above their alpha. The renderer requires valid
/// premultiplied pixels (each channel at most alpha), so fix both cases.
fn make_valid_premultiplied(pixels: &mut [u8]) {
    if pixels.chunks_exact(4).all(|px| px[3] == 0) {
        for px in pixels.chunks_exact_mut(4) {
            px[3] = 255;
        }
        return;
    }
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3];
        px[0] = px[0].min(a);
        px[1] = px[1].min(a);
        px[2] = px[2].min(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstallers_links_and_docs_are_not_apps() {
        assert!(is_app_entry(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "Calculator"
        ));
        assert!(is_app_entry(
            "{6D809377-6AF0-444B-8957-A3773F02200E}\\Git\\git-bash.exe",
            "Git Bash"
        ));
        assert!(!is_app_entry("{X}\\App\\unins000.exe", "Uninstall App"));
        assert!(!is_app_entry(
            "{X}\\Foo\\Foo Uninstall.exe",
            "Foo Uninstall"
        ));
        assert!(!is_app_entry("https://example.com/", "Website"));
        assert!(!is_app_entry("{X}\\Docs\\readme.txt", "Readme"));
        assert!(!is_app_entry("{X}\\Docs\\manual.chm", "Manual"));
        assert!(!is_app_entry("id", "   "));
    }

    #[test]
    fn swaps_red_and_blue() {
        let mut px = vec![1, 2, 3, 4, 5, 6, 7, 8];
        bgra_to_rgba(&mut px);
        assert_eq!(px, vec![3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn opaque_icons_without_alpha_become_opaque() {
        let mut px = vec![10, 20, 30, 0, 40, 50, 60, 0];
        make_valid_premultiplied(&mut px);
        assert_eq!(px, vec![10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn channels_are_clamped_to_alpha() {
        let mut px = vec![200, 10, 90, 100, 0, 0, 0, 0];
        make_valid_premultiplied(&mut px);
        assert_eq!(px, vec![100, 10, 90, 100, 0, 0, 0, 0]);
    }

    /// Hits the real shell; run with `cargo test -- --ignored` on Windows.
    #[test]
    #[ignore = "enumerates the real Start menu"]
    fn enumerates_real_start_menu_apps() {
        init_com_for_thread();
        let apps = enumerate().expect("Apps folder enumeration");
        assert!(apps.len() > 5, "found only {} apps", apps.len());
        let first = &apps[0];
        let icon = icon(&first.id, 32).expect("icon");
        assert_eq!(
            icon.as_bytes().len(),
            (icon.width() * icon.height() * 4) as usize
        );
    }
}
