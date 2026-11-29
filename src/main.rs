#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod doc;
mod search;
mod theme;
mod view;

use crossbeam_channel::{Receiver, unbounded};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

/// Single instance: if Pastel is already running, hand it our paths and exit.
/// Otherwise listen for paths from later launches. Returns None when we should exit.
fn single_instance(paths: &[PathBuf]) -> Option<Receiver<PathBuf>> {
    use interprocess::local_socket::{
        GenericNamespaced, ListenerOptions, Stream, ToNsName, prelude::*,
    };
    let (tx, rx) = unbounded();
    let Ok(name) = "pastel-pdf-reader.sock".to_ns_name::<GenericNamespaced>() else {
        return Some(rx);
    };
    if let Ok(mut conn) = Stream::connect(name.clone()) {
        let msg: String = paths.iter().map(|p| format!("{}\n", p.display())).collect();
        if conn.write_all(msg.as_bytes()).is_ok() {
            return None;
        }
    }
    // ponytail: if the name is held by a stale socket we just run without single-instance.
    if let Ok(listener) = ListenerOptions::new().name(name).create_sync() {
        std::thread::spawn(move || {
            for conn in listener.incoming().filter_map(Result::ok) {
                for line in BufReader::new(conn).lines().map_while(Result::ok) {
                    let p = PathBuf::from(line.trim());
                    if p.is_file() {
                        let _ = tx.send(p);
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

fn main() -> eframe::Result {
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
            .with_app_id("pastel")
            .with_inner_size([1180.0, 820.0])
            .with_min_inner_size([480.0, 360.0])
            .with_drag_and_drop(true)
            .with_decorations(cfg!(target_os = "macos")), // window controls live in the tab strip
        persist_window: true,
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
