//! OS desktop notifications for completed local operations.

pub fn send(title: &str, body: &str) -> Result<(), String> {
    notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .show()
        .map(|_| ())
        .map_err(|error| format!("Desktop notification was unavailable: {error}"))
}
