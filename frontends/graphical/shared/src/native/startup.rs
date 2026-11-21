//! One automatic installed-runtime invocation below Relay; retries only verify
//! the descriptor retained by that invocation. Never reopen a current path.
use super::{
    operations::{self, Invocation, Owner},
    NativeAuthority,
};
use crate::features::authority_retirement::{Epoch, Refusal, Relay};
use dioxus::prelude::*;
use kanto_client::local::{daemon_executable, LocalInstallation};
use std::{cell::RefCell, future::Future, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Purpose {
    Automatic,
    VerifyOriginal,
}
#[derive(Clone)]
struct Request {
    invocation: Invocation,
    purpose: Purpose,
}
#[derive(Clone)]
pub(super) struct Reply<T> {
    pub(super) invocation: Invocation,
    pub(super) value: Result<T, String>,
}
#[derive(Clone)]
pub(super) struct Producer<T: 'static> {
    owner: Owner,
    request: Signal<Request>,
    pub(super) reply: Resource<Reply<T>>,
}
// The hook is also exercised by VirtualDom fixtures without opening an OS root.
// Only the supplied concrete native invocation performs attach/start.
pub(super) fn use_producer<T: 'static, F: Future<Output = Result<T, String>> + 'static>(
    epoch: Epoch,
    mut invoke: impl FnMut(Invocation, Purpose) -> F + 'static,
) -> Producer<T> {
    let owner = operations::use_owner();
    let request = use_signal(|| Request {
        invocation: owner
            .begin(epoch)
            .expect("native producer mounts under current Relay"),
        purpose: Purpose::Automatic,
    });
    let reply = use_resource(move || {
        let request = request();
        let future = invoke(request.invocation.clone(), request.purpose);
        async move {
            let value = if request.invocation.current() {
                future.await
            } else {
                Err(Refusal::Stale.message().into())
            };
            Reply {
                invocation: request.invocation,
                value,
            }
        }
    });
    Producer {
        owner,
        request,
        reply,
    }
}
pub(super) fn publication_epoch(
    invocation: &Invocation,
    replacing: bool,
) -> Result<Epoch, Refusal> {
    invocation.check()?;
    let relay = invocation.epoch.relay()?;
    if replacing {
        relay.retire(&invocation.epoch)
    } else {
        relay
            .check(&invocation.epoch)
            .map(|_| invocation.epoch.clone())
    }
}
impl<T> Producer<T> {
    pub(super) fn cancel_retired(&mut self) {
        if !self.request.peek().invocation.current()
            && *self.reply.state().peek() == UseResourceState::Pending
        {
            // Actual Dioxus future cancellation, not just a label. A daemon
            // already spawned by its existing owner is not killed/replayed.
            self.reply.cancel();
        }
    }
    #[cfg(test)]
    pub(super) fn invocation(&self) -> Invocation {
        self.request.peek().invocation.clone()
    }
    pub(super) fn verify(&mut self, relay: &Relay) -> Result<(), Refusal> {
        let epoch = relay.capture();
        // Refusal is synchronous, before invalidating a request or any IO.
        relay.check(&epoch)?;
        let invocation = self.owner.begin(epoch)?;
        self.request.set(Request {
            invocation,
            purpose: Purpose::VerifyOriginal,
        });
        Ok(())
    }
}

// No Debug/serialization: these retain protected native handles, not view data.
pub(super) struct OriginalInstallation {
    handle: RefCell<Option<Result<LocalInstallation, String>>>,
}
#[derive(Clone)]
pub(super) struct NativeStartup {
    pub(super) producer: Producer<NativeAuthority>,
}
pub(super) fn provide(epoch: Epoch) -> NativeStartup {
    let original = use_hook(|| {
        Rc::new(OriginalInstallation {
            handle: RefCell::new(None),
        })
    });
    let producer = use_producer(epoch, move |invocation, purpose| {
        let original = original.clone();
        async move {
            invocation
                .check()
                .map_err(|refusal| refusal.message().to_owned())?;
            if original.handle.borrow().is_none() {
                if purpose != Purpose::Automatic {
                    return Err("Couldn't identify the installation. Restart the app.".into());
                }
                // Capture once on the original future's first poll, never on a
                // render/read or retry. LocalInstallation retains Directory.
                *original.handle.borrow_mut() = Some(LocalInstallation::default_installation().map_err(|_| {
                    "Couldn't open the installation. Check its configuration and restart the app.".to_owned()
                }));
            }
            let installation = original
                .handle
                .borrow()
                .as_ref()
                .expect("captured above")
                .clone()?;
            let daemon = match installation.connect().await {
                Ok(daemon) => daemon,
                Err(_) if purpose == Purpose::Automatic => {
                    invocation
                        .check()
                        .map_err(|refusal| refusal.message().to_owned())?;
                    let executable = daemon_executable().map_err(|_| {
                        "kanto-daemon is missing. Install it next to this app.".to_owned()
                    })?;
                    // SAME existing lock/start owner; only this original
                    // invocation can request start. No second start on retry.
                    installation
                        .ensure_running(&executable)
                        .await
                        .map_err(|_| "Kanto didn't start. See daemon.log for details.".to_owned())?
                }
                Err(_) => {
                    return Err("The installation isn't ready. Fix it, then check again.".into())
                }
            };
            invocation
                .check()
                .map_err(|refusal| refusal.message().to_owned())?;
            Ok(NativeAuthority {
                daemon: Arc::new(daemon),
                original,
                invocation,
            })
        }
    });
    use_context_provider(|| NativeStartup { producer })
}
