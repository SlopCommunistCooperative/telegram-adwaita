// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` project.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
use futures_channel::oneshot;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::RwLock;

pub(super) struct Observer {
    requests: RwLock<HashMap<u32, oneshot::Sender<Value>>>,
}

/// RAII guard that removes a pending request from `Observer::requests` if the
/// caller's future is dropped/cancelled before TDLib replies.
pub(super) struct RequestGuard<'a> {
    observer: &'a Observer,
    extra: u32,
    armed: bool,
}

impl RequestGuard<'_> {
    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.observer
                .requests
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.extra);
        }
    }
}

impl Observer {
    pub fn new() -> Self {
        Observer {
            requests: RwLock::default(),
        }
    }

    pub fn subscribe(&self, extra: u32) -> (oneshot::Receiver<Value>, RequestGuard<'_>) {
        let (sender, receiver) = oneshot::channel();
        self.requests
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(extra, sender);
        (
            receiver,
            RequestGuard {
                observer: self,
                extra,
                armed: true,
            },
        )
    }

    pub fn notify(&self, response: Value) {
        let Some(extra) = response
            .get("@extra")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
        else {
            log::warn!("Got a response with missing or invalid @extra");
            return;
        };

        match self
            .requests
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&extra)
        {
            Some(sender) => {
                if sender.send(response).is_err() {
                    log::warn!("Got a response of an unaccessible request");
                }
            }
            None => {
                log::warn!("Got a response of an unknown request");
            }
        }
    }

    #[cfg(test)]
    fn pending_len(&self) -> usize {
        self.requests
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    fn noop_waker() -> Waker {
        unsafe fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        unsafe fn wake(_: *const ()) {}
        unsafe fn wake_by_ref(_: *const ()) {}
        unsafe fn drop(_: *const ()) {}

        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake_by_ref, drop);
        unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
    }

    #[test]
    fn subscribe_and_notify_delivers_response_and_cleans_up() {
        let observer = Observer::new();
        let (mut rx, mut guard) = observer.subscribe(42);
        assert_eq!(observer.pending_len(), 1);

        observer.notify(serde_json::json!({"@extra": 42, "@type": "ok"}));
        assert_eq!(observer.pending_len(), 0);

        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);
        let poll = Pin::new(&mut rx).poll(&mut cx);
        assert!(matches!(poll, Poll::Ready(Ok(ref v)) if v["@type"] == "ok"));
        guard.disarm();
        drop(guard);
        assert_eq!(observer.pending_len(), 0);
    }

    #[test]
    fn dropping_cancelled_future_removes_pending_entry() {
        let observer = Observer::new();

        {
            let fut = Box::pin(async {
                let (rx, mut guard) = observer.subscribe(99);
                let res = rx.await;
                guard.disarm();
                res
            });
            let waker = noop_waker();
            let mut cx = Context::from_waker(&waker);
            let mut fut = fut;
            assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
            assert_eq!(observer.pending_len(), 1);
            // Drop future while awaiting response.
        }

        assert_eq!(observer.pending_len(), 0);
        // Late response after cancellation must not panic.
        observer.notify(serde_json::json!({"@extra": 99, "@type": "ok"}));
        assert_eq!(observer.pending_len(), 0);
    }

    #[test]
    fn notify_with_invalid_extra_does_not_panic() {
        let observer = Observer::new();
        observer.notify(serde_json::json!({"@type": "ok"}));
        observer.notify(serde_json::json!({"@extra": "not-a-number"}));
        observer.notify(serde_json::json!({"@extra": u64::MAX}));
        assert_eq!(observer.pending_len(), 0);
    }
}
