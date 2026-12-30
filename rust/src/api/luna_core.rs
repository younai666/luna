#[flutter_rust_bridge::frb(init)]
pub fn init_app() {}

#[flutter_rust_bridge::frb(sync)]
pub fn engine_status() -> String {
    "luna-rust-core 0.1.0 (ready)".to_string()
}

#[cfg(test)]
#[test]
fn engine_status_is_non_empty() {
    assert_eq!(engine_status(), "luna-rust-core 0.1.0 (ready)");
}

#[flutter_rust_bridge::frb(sync)]
pub fn start_luna_request() -> u32 {
    crate::request_tasks::start()
}

#[flutter_rust_bridge::frb(sync)]
pub fn luna_request_process_id() -> String {
    crate::request_tasks::process_id().to_owned()
}

#[flutter_rust_bridge::frb(sync)]
pub fn cancel_luna_request(id: u32) {
    crate::request_tasks::cancel(id);
}
