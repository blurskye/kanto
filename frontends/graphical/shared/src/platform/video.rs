//! Native presentation is UI-thread-only; decoder I/O must never depend on that
//! thread (MediaPlayer can synchronously wait for reads during preparation).
use dioxus::mobile::wry::{
    prelude::{jni::JavaVM, GlobalRef},
    JniHandle, WebViewExtAndroid,
};
use kanto_client::connection::ClientError;
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

type Bridge = (GlobalRef, Arc<JavaVM>);
pub(crate) struct Presentation {
    pub origin: Option<crate::primitives::motion::Rect>,
    pub poster: Vec<u8>,
    pub reduced: bool,
}
pub(crate) struct Session {
    handle: JniHandle,
    id: i64,
    alive: Arc<AtomicBool>,
    source: RefCell<Option<Bridge>>,
}
impl Session {
    pub fn new() -> Result<Self, ClientError> {
        let window = dioxus::prelude::try_consume_context::<dioxus::mobile::DesktopContext>()
            .ok_or(ClientError::Incompatible)?;
        Ok(Self {
            handle: window.webview.handle(),
            id: (super::clock::now_nanos() & i64::MAX as u128) as i64,
            alive: Arc::new(AtomicBool::new(true)),
            source: RefCell::new(None),
        })
    }
    pub async fn open(
        &self,
        file: Option<Arc<std::fs::File>>,
        total: u64,
        title: String,
        streaming: bool,
        presentation: Presentation,
    ) -> Result<(), ClientError> {
        let total = i64::try_from(total).map_err(|_| ClientError::InvalidRequest)?;
        let (send, receive) = futures_channel::oneshot::channel();
        let alive = self.alive.clone();
        let id = self.id;
        self.handle.exec(move |env, activity, _| {
            let result: Result<Option<Bridge>, ClientError> = (|| {
                if !alive.load(Ordering::Acquire) {
                    return Err(ClientError::StaleContext);
                }
                use std::os::fd::AsRawFd;
                let title = env
                    .new_string(title)
                    .map_err(|_| ClientError::InvalidRequest)?;
                let r = presentation
                    .origin
                    .filter(|r| r.valid())
                    .unwrap_or_default();
                let rect = env
                    .new_double_array(4)
                    .map_err(|_| ClientError::InvalidRequest)?;
                env.set_double_array_region(&rect, 0, &[r.x, r.y, r.w, r.h])
                    .map_err(|_| ClientError::InvalidRequest)?;
                let poster = env
                    .byte_array_from_slice(&presentation.poster)
                    .map_err(|_| ClientError::InvalidRequest)?;
                let source = env
                    .call_method(
                        activity,
                        "openVideo",
                        "(JIJLjava/lang/String;Z[D[BZ)Landroid/media/MediaDataSource;",
                        &[
                            id.into(),
                            file.as_ref().map_or(-1, |f| f.as_raw_fd()).into(),
                            total.into(),
                            (&title).into(),
                            streaming.into(),
                            (&rect).into(),
                            (&poster).into(),
                            presentation.reduced.into(),
                        ],
                    )
                    .and_then(|value| value.l())
                    .map_err(|_| ClientError::InvalidRequest)?;
                if source.is_null() {
                    return Ok(None);
                }
                Ok(Some((
                    env.new_global_ref(source)
                        .map_err(|_| ClientError::InvalidRequest)?,
                    Arc::new(env.get_java_vm().map_err(|_| ClientError::InvalidRequest)?),
                )))
            })();
            if result.is_err() {
                let _ = env.exception_clear();
            }
            let _ = send.send(result);
        });
        *self.source.borrow_mut() = receive.await.map_err(|_| ClientError::InvalidRequest)??;
        Ok(())
    }
    pub fn poster(&self, bytes: Vec<u8>) {
        if bytes.len() > kanto_contracts::attachments::ATTACHMENT_EXPANDED_PREVIEW_BYTES {
            return;
        }
        let id = self.id;
        let alive = self.alive.clone();
        self.handle.exec(move |env, activity, _| {
            if !alive.load(Ordering::Acquire) {
                return;
            }
            let result = env.byte_array_from_slice(&bytes).and_then(|bytes| {
                env.call_method(
                    activity,
                    "updateVideoPoster",
                    "(J[B)V",
                    &[id.into(), (&bytes).into()],
                )
            });
            if result.is_err() {
                let _ = env.exception_clear();
            }
        });
    }
    pub async fn next_read(&self) -> Result<Option<(i64, u64)>, ClientError> {
        let (source, vm) = self
            .source
            .borrow()
            .clone()
            .ok_or(ClientError::InvalidRequest)?;
        // One waiter per live player. Source.close resolves it on dismissal,
        // including when Dioxus has already cancelled the awaiting future.
        blocking::unblock(move || {
            let mut env = vm
                .attach_current_thread()
                .map_err(|_| ClientError::InvalidRequest)?;
            let result = (|| {
                let future = env
                    .call_method(
                        source.as_obj(),
                        "next",
                        "()Ljava/util/concurrent/CompletableFuture;",
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| ClientError::InvalidRequest)?;
                let value = env
                    .call_method(future, "get", "()Ljava/lang/Object;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| ClientError::InvalidRequest)?;
                let text: String = env
                    .get_string(&value.into())
                    .map_err(|_| ClientError::InvalidResponse)?
                    .into();
                serde_json::from_str(&text).map_err(|_| ClientError::InvalidResponse)
            })();
            if result.is_err() {
                let _ = env.exception_clear();
            }
            result
        })
        .await
    }
    pub async fn reply(&self, ticket: i64, bytes: Arc<Vec<u8>>) -> Result<(), ClientError> {
        if bytes.len() > kanto_contracts::attachments::ATTACHMENT_CHUNK_BYTES {
            return Err(ClientError::InvalidRequest);
        }
        let (source, vm) = self
            .source
            .borrow()
            .clone()
            .ok_or(ClientError::InvalidRequest)?;
        blocking::unblock(move || {
            let mut env = vm
                .attach_current_thread()
                .map_err(|_| ClientError::InvalidRequest)?;
            let result = (|| {
                let bytes = env
                    .byte_array_from_slice(&bytes)
                    .map_err(|_| ClientError::InvalidRequest)?;
                env.call_method(
                    source.as_obj(),
                    "complete",
                    "(J[B)V",
                    &[ticket.into(), (&bytes).into()],
                )
                .map_err(|_| ClientError::InvalidRequest)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = env.exception_clear();
            }
            result
        })
        .await
    }
    pub async fn attach_file(&self, file: Arc<std::fs::File>) -> Result<(), ClientError> {
        let (send, receive) = futures_channel::oneshot::channel();
        let id = self.id;
        self.handle.exec(move |env, activity, _| {
            use std::os::fd::AsRawFd;
            let result = env
                .call_method(
                    activity,
                    "attachVideoFile",
                    "(JI)V",
                    &[id.into(), file.as_raw_fd().into()],
                )
                .map(|_| ())
                .map_err(|_| ClientError::InvalidRequest);
            if result.is_err() {
                let _ = env.exception_clear();
            }
            let _ = send.send(result);
        });
        receive.await.map_err(|_| ClientError::InvalidRequest)?
    }
    fn close_source(&self) {
        if let Some((source, vm)) = self.source.borrow().as_ref() {
            if let Ok(mut env) = vm.attach_current_thread() {
                if env
                    .call_method(source.as_obj(), "close", "()V", &[])
                    .is_err()
                {
                    let _ = env.exception_clear();
                }
            }
        }
    }
    pub fn fail(&self) {
        self.close_source();
        let id = self.id;
        self.handle.exec(move |env, activity, _| {
            if env
                .call_method(activity, "failVideo", "(J)V", &[id.into()])
                .is_err()
            {
                let _ = env.exception_clear();
            }
        });
    }
    pub async fn is_open(&self) -> Result<bool, ClientError> {
        let (send, receive) = futures_channel::oneshot::channel();
        let id = self.id;
        self.handle.exec(move |env, activity, _| {
            let result = env
                .call_method(activity, "isVideoOpen", "(J)Z", &[id.into()])
                .and_then(|value| value.z())
                .map_err(|_| ClientError::InvalidRequest);
            if result.is_err() {
                let _ = env.exception_clear();
            }
            let _ = send.send(result);
        });
        receive.await.map_err(|_| ClientError::InvalidRequest)?
    }
    pub fn close(&self) {
        if !self.alive.swap(false, Ordering::AcqRel) {
            return;
        }
        self.close_source();
        let id = self.id;
        self.handle.exec(move |env, activity, _| {
            if env
                .call_method(activity, "closeVideo", "(J)V", &[id.into()])
                .is_err()
            {
                let _ = env.exception_clear();
            }
        });
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
