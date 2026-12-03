#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use fits_inspector_lib::app;
use fits_inspector_lib::types::plausible_geometry;

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Initialise Rayon's global thread pool to use every available hardware
    // thread. Without this, Rayon defaults to num_cpus which can be
    // under-counted on Windows with large hybrid-core CPUs (e.g. 32-thread
    // machines only seeing 16 in the default pool).
    let num_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8);
    rayon::ThreadPoolBuilder::new()
        .num_threads(num_cores)
        .thread_name(|i| format!("rayon-worker-{}", i))
        .build_global()
        .ok(); // ignore error if the pool was already initialised
    log::info!("Rayon global thread pool: {} threads", num_cores);

    // [FOLDER] [--window-size WIDTHxHEIGHT], see `cli.rs`.
    let cli = fits_inspector_lib::cli::parse(std::env::args_os().skip(1));
    for e in &cli.errors {
        log::warn!("{}", e);
    }

    let saved = fits_inspector_lib::settings_store::load().main_window.filter(|g| plausible_geometry(*g));
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("FitsInspector")
        .with_icon(app::load_app_icon());
    viewport = match (cli.window_size, saved) {
        // Fixed size for screencasts: not resizable. The app corrects it to exact screen pixels
        // once the display scale is known.
        (Some([w, h]), saved) => {
            let v = viewport.with_inner_size([w as f32, h as f32]).with_resizable(false).with_maximize_button(false);
            match saved {
                Some([x, y, _, _]) => v.with_position([x, y]),
                None => v,
            }
        }
        // Otherwise start where the window was last time, or as a normal 1600×960 window.
        (None, Some([x, y, w, h])) => viewport.with_min_inner_size([960.0, 640.0]).with_position([x, y]).with_inner_size([w, h]),
        (None, None) => viewport.with_min_inner_size([960.0, 640.0]).with_inner_size([1600.0, 960.0]),
    };
    let native_options = eframe::NativeOptions { viewport, ..Default::default() };

    eframe::run_native(
        "FitsInspector",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::FitsInspectorApp::new(cc, cli)))),
    )
}
