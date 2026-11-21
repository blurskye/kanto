use super::{
    actions,
    state::{Phase, Turn},
    *,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[test]
fn releasing_sends_the_clip_but_closing_stops_capture_without_sending() {
    fn fixture() -> Element {
        let media = super::super::media_interaction::ForegroundMedia(use_signal(Default::default));
        let mut voice = provide(media);
        use_hook(move || {
            let owner = super::super::media_interaction::resource_owner(media);
            owner.set_foreground(true);
            let lease = owner.claim().unwrap();
            let released = Arc::new(AtomicBool::new(false));
            {
                let mut state = voice.state.write();
                state.open = true;
                state.phase = Phase::Live;
                state.turn = Turn::Holding {
                    turn: 1,
                    release: released.clone(),
                };
            }
            actions::release(voice);
            assert!(released.load(Ordering::Acquire));
            assert!(lease.active(), "release lets the capture finish normally");
            released.store(false, Ordering::Release);
            actions::close(voice);
            assert!(!lease.active());
            assert!(
                !released.load(Ordering::Acquire),
                "closing must not upload a held clip"
            );
            assert!(!voice.state.peek().open);
            assert!(
                matches!(voice.state.peek().phase, Phase::Live),
                "hiding is not hanging up"
            );
            assert!(actions::blocks_retirement(voice));
            voice.state.write().phase = Phase::Ended(None);
            assert!(!actions::blocks_retirement(voice));
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}
