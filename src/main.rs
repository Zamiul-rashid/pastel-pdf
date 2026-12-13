#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod copytext;
mod doc;
mod search;
mod theme;
mod view;

use crossbeam_channel::{Receiver, unbounded};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;

/// Messages from later launches to the running instance.
pub enum Ipc {
    Open(PathBuf),
    /// A newer version started and there is no unsaved work: save the session and exit.
    Quit,
    /// A different version is installed, but there is unsaved work: tell the user to restart.
    Updated(String),
}

/// Set by the UI every frame; read by the IPC thread to decide whether an update may take over.
pub static UNSAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Unix: Linux abstract sockets and macOS /tmp sockets have no access control, so only talk to
/// our own user. (Windows: the pipe's default DACL already denies other users write access.)
fn same_user(s: &interprocess::local_socket::Stream) -> bool {
    #[cfg(unix)]
    {
        use interprocess::local_socket::traits::StreamCommon as _;
        s.peer_creds().ok().and_then(|c| c.euid()) == Some(unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    {
        let _ = s;
        true
    }
}

/// Single instance. Protocol (one connection): "V <version>\n", one path per line, blank line;
/// the running instance answers "OK" (it opened the paths) or "BYE" (it is older and exits;
/// the new launch takes over and restores the session). Returns None when we should exit.
fn single_instance(paths: &[PathBuf]) -> Option<Receiver<Ipc>> {
    use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, ToNsName, prelude::*};
    use std::time::Duration;
    let (tx, rx) = unbounded();
    #[cfg(target_os = "macos")]
    macos::accept_finder_opens(tx.clone());
    let Ok(name) = "pastel-pdf-reader.sock".to_ns_name::<GenericNamespaced>() else {
        return Some(rx);
    };
    if let Ok(mut conn) = Stream::connect(name.clone()) {
        // Someone else's socket, or a path the line protocol can't carry: run on our own.
        if !same_user(&conn) || paths.iter().any(|p| p.to_str().is_none_or(|s| s.contains('\n'))) {
            return Some(rx);
        }
        let mut msg = format!("V {VERSION}\n");
        msg.extend(paths.iter().map(|p| format!("{}\n", p.display())));
        msg.push('\n');
        if conn.write_all(msg.as_bytes()).is_err() {
            return None;
        }
        // Read the reply on a thread so an old instance that never answers can't hang us.
        let (rtx, rrx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(conn).read_line(&mut line);
            let _ = rtx.send(line);
        });
        let reply = rrx.recv_timeout(Duration::from_millis(1500)).unwrap_or_default();
        if reply.trim() != "BYE" {
            return None; // handled by the running instance (or a pre-0.1.6 one that doesn't reply)
        }
        // The old instance is saving its session and exiting; wait until its socket is gone.
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if Stream::connect(name.clone()).is_err() {
                break;
            }
        }
    }
    // ponytail: if the name is held by a stale socket we just run without single-instance.
    if let Ok(listener) = ListenerOptions::new().name(name).create_sync() {
        std::thread::spawn(move || {
            let mut quitting = false;
            for conn in listener.incoming().filter_map(Result::ok) {
                if !same_user(&conn) {
                    continue;
                }
                // A client that stalls or floods must not block or grow this loop.
                let _ = conn.set_recv_timeout(Some(Duration::from_millis(500)));
                let mut reader = BufReader::new(conn).take(64 * 1024);
                let (mut version, mut opened, mut done) = (None, vec![], false);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    if line == "\n" {
                        done = true;
                        break;
                    }
                    let l = line.strip_suffix('\n').unwrap_or(&line); // no trim: names may end in spaces
                    match l.strip_prefix("V ").filter(|_| version.is_none() && opened.is_empty()) {
                        Some(v) => version = Some(v.to_string()),
                        None => opened.push(PathBuf::from(l)),
                    }
                    line.clear();
                }
                if quitting || !done {
                    continue;
                }
                let other = version.filter(|v| {
                    v != VERSION && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
                });
                let unsaved = UNSAVED.load(std::sync::atomic::Ordering::Relaxed);
                let bye = other.is_some() && !unsaved;
                let _ = reader.get_mut().get_mut().write_all(if bye { b"BYE\n" } else { b"OK\n" });
                if bye {
                    quitting = true;
                    let _ = tx.send(Ipc::Quit);
                } else {
                    for p in opened.into_iter().filter(|p| p.is_file()) {
                        let _ = tx.send(Ipc::Open(p));
                    }
                    if let Some(v) = other {
                        let _ = tx.send(Ipc::Updated(v));
                    }
                }
                if let Some(ctx) = CTX.get() {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            }
        });
    }
    Some(rx)
}

static CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Finder (double-click, Open With, `open -a`) hands files over as `application:openURLs:` on the
/// app delegate, not as argv. winit's delegate lacks that method, so macOS would show
/// "Pastel cannot open files in the PDF Document format".
#[cfg(target_os = "macos")]
mod macos {
    use super::{CTX, Ipc};
    use objc2::runtime::{AnyClass, AnyObject, Sel};
    use objc2::{ClassType, ffi, sel};
    use objc2_foundation::{NSArray, NSObject, NSURL};
    use std::sync::OnceLock;

    static TX: OnceLock<crossbeam_channel::Sender<Ipc>> = OnceLock::new();

    unsafe extern "C" fn open_urls(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject, urls: *mut NSArray<NSURL>) {
        let (Some(urls), Some(tx)) = (unsafe { urls.as_ref() }, TX.get()) else { return };
        for url in urls.iter() {
            // Only file:// URLs: path() of https://host/etc/passwd would be "/etc/passwd".
            if !unsafe { url.isFileURL() } {
                continue;
            }
            if let Some(path) = unsafe { url.path() } {
                let _ = tx.send(Ipc::Open(path.to_string().into()));
            }
        }
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    /// Must run before the event loop starts: files from a Finder launch arrive during startup.
    // ponytail: the method goes on NSObject, which winit's delegate class inherits from, because
    // that class is only created inside eframe::run_native. AppKit only asks the app delegate.
    pub fn accept_finder_opens(tx: crossbeam_channel::Sender<Ipc>) {
        let _ = TX.set(tx);
        let imp: unsafe extern "C" fn(*mut AnyObject, Sel, *mut AnyObject, *mut NSArray<NSURL>) = open_urls;
        let cls: &AnyClass = NSObject::class();
        unsafe {
            ffi::class_addMethod(
                cls as *const AnyClass as *mut ffi::objc_class,
                sel!(application:openURLs:).as_ptr(),
                Some(std::mem::transmute::<_, unsafe extern "C" fn()>(imp)),
                c"v@:@@".as_ptr(),
            );
        }
    }
}

/// Window icon (child windows inherit it from the root window).
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()
}

/// `pastel-pdf --version`: prints the version and whether PDFium loads (used to smoke-test packages).
fn print_version() {
    #[cfg(windows)]
    {
        // The release exe is a GUI-subsystem app with no console; borrow the parent's, unless
        // stdout is already redirected (pipe/file), which works without it.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(n: u32) -> isize;
            fn AttachConsole(pid: u32) -> i32;
        }
        unsafe {
            if matches!(GetStdHandle(-11i32 as u32), 0 | -1) {
                AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
            }
        }
    }
    let pdfium = if doc::pdfium().is_ok() { "ok" } else { "not found" };
    println!("pastel-pdf {VERSION} (PDFium: {pdfium})");
}

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).is_some_and(|a| a == "--version" || a == "-V") {
        print_version();
        return Ok(());
    }
    let paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect();
    let Some(ipc) = single_instance(&paths) else {
        return Ok(());
    };

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pastel")
            .with_app_id("pastel-pdf") // = the .desktop file, so Wayland shows its icon
            .with_inner_size([1180.0, 820.0])
            .with_min_inner_size([480.0, 360.0])
            .with_drag_and_drop(true)
            .with_icon(icon())
            .with_decorations(cfg!(target_os = "macos")), // window controls live in the tab strip
        persist_window: true,
        // Keep settings where <= 0.1.x saved them (app id "pastel"), so upgrades keep the session.
        persistence_path: eframe::storage_dir("pastel").map(|d| d.join("app.ron")),
        ..Default::default()
    };
    // Integrated (low-power) GPU unless the user opted in: less power, ~20% less memory,
    // and a hybrid laptop's discrete GPU stays asleep. WGPU_POWER_PREF still overrides.
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut options.wgpu_options.wgpu_setup {
            let perf = app::gpu_performance_flag().is_some_and(|f| f.exists());
            c.power_preference = if perf {
                eframe::wgpu::PowerPreference::HighPerformance
            } else {
                eframe::wgpu::PowerPreference::LowPower
            };
        }
    }
    // Small GPU memory blocks instead of large pre-reserved pools (wgpu defaults to speed).
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut options.wgpu_options.wgpu_setup {
        let base = c.device_descriptor.clone();
        c.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut d = base(adapter);
            d.memory_hints = eframe::wgpu::MemoryHints::MemoryUsage;
            d
        });
    }
    eframe::run_native(
        "Pastel",
        options,
        Box::new(move |cc| {
            let _ = CTX.set(cc.egui_ctx.clone());
            Ok(Box::new(app::App::new(cc, paths, ipc)))
        }),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_decodes() {
        let icon = super::icon();
        assert_eq!((icon.width, icon.height), (256, 256));
    }
}
