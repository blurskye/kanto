//! One OS focus subscription per physical playback lease. No global player or
//! callback can interrupt a later lease, and closing wakes and joins the waiter.
use dioxus::mobile::wry::prelude::jni::{
    objects::{GlobalRef, JObject},
    JNIEnv, JavaVM,
};
use kanto_client::connection::ClientError;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Weak,
};

pub(super) struct Focus {
    vm: Arc<JavaVM>,
    manager: GlobalRef,
    events: GlobalRef,
    request: Option<GlobalRef>,
    waiter: Option<std::thread::JoinHandle<()>>,
    closed: Arc<AtomicBool>,
}

impl Drop for Focus {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = env.exception_clear();
            let _ = env.call_method(self.events.as_obj(), "close", "()V", &[]);
            let _ = env.exception_clear();
            if let Some(request) = &self.request {
                let _ = env.call_method(
                    self.manager.as_obj(),
                    "abandonAudioFocusRequest",
                    "(Landroid/media/AudioFocusRequest;)I",
                    &[request.as_obj().into()],
                );
            } else {
                let _ = env.call_method(
                    self.manager.as_obj(),
                    "abandonAudioFocus",
                    "(Landroid/media/AudioManager$OnAudioFocusChangeListener;)I",
                    &[self.events.as_obj().into()],
                );
            }
            let _ = env.exception_clear();
        }
        if let Some(waiter) = self.waiter.take() {
            let _ = waiter.join();
        }
    }
}

pub(super) fn attributes(env: &mut JNIEnv<'_>) -> Result<GlobalRef, ClientError> {
    let result = (|| {
        let builder = env.new_object("android/media/AudioAttributes$Builder", "()V", &[])?;
        env.call_method(
            &builder,
            "setUsage",
            "(I)Landroid/media/AudioAttributes$Builder;",
            &[1.into()],
        )?;
        env.call_method(
            &builder,
            "setContentType",
            "(I)Landroid/media/AudioAttributes$Builder;",
            &[1.into()],
        )?;
        let value = env
            .call_method(&builder, "build", "()Landroid/media/AudioAttributes;", &[])?
            .l()?;
        env.new_global_ref(value)
    })();
    result.map_err(|_: dioxus::mobile::wry::prelude::jni::errors::Error| ClientError::Incompatible)
}

impl Focus {
    pub(super) fn acquire(
        env: &mut JNIEnv<'_>,
        activity: &JObject<'_>,
        attributes: &GlobalRef,
        vm: Arc<JavaVM>,
        alive: Weak<AtomicBool>,
    ) -> Result<Self, ClientError> {
        if !alive.upgrade().is_some_and(|v| v.load(Ordering::Acquire)) {
            return Err(ClientError::StaleContext);
        }
        let result = (|| {
            let service = env.new_string("audio")?;
            let manager = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&service).into()])?.l()?;
            let events = env.call_method(activity, "audioFocusEvents", "()Ldev/dioxus/main/AudioFocusEvents;", &[])?.l()?;
            let manager = env.new_global_ref(manager)?;
            let events = env.new_global_ref(events)?;
            let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
            let request = if sdk >= 26 {
                let builder = env.new_object("android/media/AudioFocusRequest$Builder", "(I)V", &[2.into()])?;
                env.call_method(&builder, "setAudioAttributes", "(Landroid/media/AudioAttributes;)Landroid/media/AudioFocusRequest$Builder;", &[attributes.as_obj().into()])?;
                env.call_method(&builder, "setWillPauseWhenDucked", "(Z)Landroid/media/AudioFocusRequest$Builder;", &[true.into()])?;
                env.call_method(&builder, "setAcceptsDelayedFocusGain", "(Z)Landroid/media/AudioFocusRequest$Builder;", &[false.into()])?;
                env.call_method(&builder, "setOnAudioFocusChangeListener", "(Landroid/media/AudioManager$OnAudioFocusChangeListener;)Landroid/media/AudioFocusRequest$Builder;", &[events.as_obj().into()])?;
                let request = env.call_method(&builder, "build", "()Landroid/media/AudioFocusRequest;", &[])?.l()?;
                Some(env.new_global_ref(request)?)
            } else { None };
            Ok::<_, dioxus::mobile::wry::prelude::jni::errors::Error>((manager, events, request))
        })().map_err(|_| ClientError::Incompatible)?;
        let (manager, events, request) = result;
        // Own cleanup before the grant. Any later failure abandons this exact
        // listener/request and cannot abandon a newer operation's focus.
        let mut focus = Self {
            vm,
            manager,
            events,
            request,
            waiter: None,
            closed: Arc::new(AtomicBool::new(false)),
        };
        let granted = if let Some(request) = &focus.request {
            env.call_method(
                focus.manager.as_obj(),
                "requestAudioFocus",
                "(Landroid/media/AudioFocusRequest;)I",
                &[request.as_obj().into()],
            )
        } else {
            env.call_method(
                focus.manager.as_obj(),
                "requestAudioFocus",
                "(Landroid/media/AudioManager$OnAudioFocusChangeListener;II)I",
                &[focus.events.as_obj().into(), 3.into(), 2.into()],
            )
        }
        .and_then(|v| v.i())
        .map_err(|_| ClientError::Incompatible)?;
        if granted != 1 {
            return Err(ClientError::Incompatible);
        }
        if !alive.upgrade().is_some_and(|v| v.load(Ordering::Acquire)) {
            return Err(ClientError::StaleContext);
        }
        let vm = focus.vm.clone();
        let events = focus.events.clone();
        let closed = focus.closed.clone();
        focus.waiter = Some(
            std::thread::Builder::new()
                .name("kanto-audio-focus".into())
                .spawn(move || {
                    let Ok(mut env) = vm.attach_current_thread() else {
                        if let Some(alive) = alive.upgrade() {
                            alive.store(false, Ordering::Release);
                        }
                        return;
                    };
                    loop {
                        if closed.load(Ordering::Acquire) {
                            break;
                        }
                        let event = env
                            .call_method(events.as_obj(), "next", "()I", &[])
                            .and_then(|v| v.i());
                        match event {
                            Ok(i32::MIN) => continue,
                            // No implicit resume: a loss, overflow or closed channel
                            // invalidates only this lease. A gain cannot revive it.
                            Ok(value) if value > 0 => continue,
                            _ => {
                                if let Some(alive) = alive.upgrade() {
                                    alive.store(false, Ordering::Release);
                                }
                                let _ = env.exception_clear();
                                break;
                            }
                        }
                    }
                })
                .map_err(|_| ClientError::Incompatible)?,
        );
        Ok(focus)
    }
}
