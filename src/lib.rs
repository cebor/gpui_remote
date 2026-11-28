#[cfg(not(target_os = "linux"))]
compile_error!("gpui_remote supports Linux only");
