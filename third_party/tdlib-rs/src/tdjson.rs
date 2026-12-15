// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` project.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double, c_int};
use std::sync::{Arc, OnceLock};

/// Optional in-process transport replacing the C `libtdjson` FFI calls.
///
/// Intended for offline UI showcases and tests where real application widgets
/// run against deterministic synthetic TDLib responses without touching the
/// network or replacing `libtdjson.so` via `LD_LIBRARY_PATH`.
pub trait Transport: Send + Sync {
    fn create_client(&self) -> i32;
    fn send(&self, client_id: i32, request: String);
    fn receive(&self, timeout: f64) -> Option<String>;
}

static CUSTOM_TRANSPORT: OnceLock<Arc<dyn Transport>> = OnceLock::new();

/// Installs a process-wide custom TDLib transport before any client is created.
/// Returns `Ok(())` on the first call and `Err` if a transport was already set.
pub fn set_transport(transport: Arc<dyn Transport>) -> Result<(), Arc<dyn Transport>> {
    CUSTOM_TRANSPORT.set(transport)
}

unsafe extern "C" {
    fn td_create_client_id() -> c_int;
    fn td_send(client_id: c_int, request: *const c_char);
    fn td_receive(timeout: c_double) -> *const c_char;
}

pub(crate) fn create_client() -> i32 {
    if let Some(transport) = CUSTOM_TRANSPORT.get() {
        return transport.create_client();
    }
    unsafe { td_create_client_id() }
}

fn sanitize_request(request: String) -> CString {
    match CString::new(request) {
        Ok(cstring) => cstring,
        Err(err) => {
            log::warn!("Stripping interior NUL bytes from TDLib request");
            let mut bytes = err.into_vec();
            bytes.retain(|&b| b != 0);
            CString::new(bytes).unwrap_or_default()
        }
    }
}

pub(crate) fn send(client_id: i32, request: String) {
    if let Some(transport) = CUSTOM_TRANSPORT.get() {
        transport.send(client_id, request);
        return;
    }
    let cstring = sanitize_request(request);
    unsafe { td_send(client_id, cstring.as_ptr()) }
}

pub(crate) fn receive(timeout: f64) -> Option<String> {
    if let Some(transport) = CUSTOM_TRANSPORT.get() {
        return transport.receive(timeout);
    }
    unsafe {
        td_receive(timeout)
            .as_ref()
            .map(|response| CStr::from_ptr(response).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_request_preserves_clean_payload() {
        let cstring = sanitize_request(r#"{"@type":"getMe"}"#.to_string());
        assert_eq!(cstring.to_str().unwrap(), r#"{"@type":"getMe"}"#);
    }

    #[test]
    fn sanitize_request_strips_interior_nul_bytes_without_panicking() {
        let payload = "\0{\"@type\":\"send\0Message\",\"text\":\"hi\0there\"}\0".to_string();
        let cstring = sanitize_request(payload);
        assert_eq!(
            cstring.to_str().unwrap(),
            r#"{"@type":"sendMessage","text":"hithere"}"#
        );
    }
}
