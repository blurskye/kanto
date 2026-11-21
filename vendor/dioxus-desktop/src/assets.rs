use dioxus_core::Callback;
use rustc_hash::FxHashMap;
use std::sync::{Arc, Mutex};
use wry::{http::Request, RequestAsyncResponder};

/// A request for an asset within dioxus-desktop.
pub type AssetRequest = Request<Vec<u8>>;

pub struct AssetHandler {
    f: Callback<(AssetRequest, RequestAsyncResponder)>,
}

#[derive(Clone)]
pub struct AssetHandlerRegistry {
    handlers: Arc<Mutex<FxHashMap<String, AssetHandler>>>,
}

impl AssetHandlerRegistry {
    pub fn new() -> Self {
        AssetHandlerRegistry {
            handlers: Default::default(),
        }
    }

    pub fn has_handler(&self, name: &str) -> bool {
        self.handlers.lock().unwrap().contains_key(name)
    }

    pub fn handle_request(
        &self,
        name: &str,
        request: AssetRequest,
        responder: RequestAsyncResponder,
    ) {
        // Android requests arrive on a WebView worker. Wait before looking up a
        // callback: the VDOM may remove its scope while this worker is waiting.
        #[cfg(target_os = "android")]
        let _lock = crate::android_sync_lock::android_runtime_lock();

        // Never retain the map guard across application code or a runtime wait.
        let handler = self.handlers.lock().unwrap().get(name).map(|handler| handler.f);
        if let Some(handler) = handler {
            handler.call((request, responder));
        } else {
            // The component can disappear between has_handler and dispatch.
            // Always settle the request instead of leaving Android waiting.
            let mut response = wry::http::Response::new(Vec::<u8>::new());
            *response.status_mut() = wry::http::StatusCode::NOT_FOUND;
            responder.respond(response);
        }
    }

    pub fn register_handler(
        &self,
        name: String,
        f: Callback<(AssetRequest, RequestAsyncResponder)>,
    ) {
        self.handlers.lock().unwrap().insert(name, AssetHandler { f });
    }

    pub fn remove_handler(&self, name: &str) -> Option<AssetHandler> {
        self.handlers.lock().unwrap().remove(name)
    }
}
