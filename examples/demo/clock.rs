//! The header clock: a timer loop that updates once a second. It lives in
//! its own file so `Remote::heartbeat` can tell it apart from activity.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::Context;

use crate::Demo;

/// Updates the demo's clock every second, as long as the demo lives.
pub fn spawn(cx: &mut Context<Demo>) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let updated = this.update(cx, |demo, cx| {
                demo.clock = now();
                cx.notify();
            });
            if updated.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// `HH:MM:SS` UTC.
pub fn now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}
