//! Owns the session's input peers. Chromium owns media capture and delivery.
use std::{future::Future, pin::Pin};
use tokio::{
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};

pub(crate) type Viewer = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone)]
pub(crate) struct Live(mpsc::Sender<Viewer>);

impl Live {
    pub(crate) fn start() -> (Self, JoinHandle<()>) {
        let (sender, mut receiver) = mpsc::channel::<Viewer>(16);
        let task = tokio::spawn(async move {
            let mut viewers = JoinSet::new();
            loop {
                tokio::select! {
                    viewer = receiver.recv() => match viewer {
                        Some(viewer) => { viewers.spawn(viewer); }
                        None => return,
                    },
                    _ = viewers.join_next(), if !viewers.is_empty() => {},
                }
            }
        });
        (Self(sender), task)
    }

    pub(crate) fn attach(&self, viewer: Viewer) -> bool {
        self.0.try_send(viewer).is_ok()
    }
}
