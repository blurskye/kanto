use super::*;
#[test]
fn finger_and_inertia_keep_ownership_until_explicit_jump_or_settlement() {
    fn root(saved: Rc<RefCell<Option<Port>>>) -> Element {
        crate::features::appearance::provide_test();
        observe(|view, _| ScrollTarget {
            top: view.top,
            smooth: false,
            following: false,
        });
        let port = use_context::<Port>();
        use_hook(move || *saved.borrow_mut() = Some(port));
        rsx! {}
    }
    let saved = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new_with_props(root, saved.clone());
    dom.rebuild_in_place();
    let port = saved.borrow().clone().unwrap();
    dom.in_scope(ScopeId::ROOT, || {
        port.0.borrow_mut().motion_target = Some(800.0);
        port.touch(true);
        assert!(
            port.0.borrow().reader_owns(f64::MAX),
            "a held finger has no timeout"
        );
        assert!(port.0.borrow().motion_target.is_none());
        port.touch(false);
        let deadline = port.0.borrow().reader_until;
        assert!(port.0.borrow().reader_owns(deadline - 1.0));
        assert!(!port.0.borrow().reader_owns(deadline));
        port.touch(true);
        port.jump();
        assert!(!port.0.borrow().touching);
        assert!(!port.0.borrow().reader_owns(1.0));
        port.0.borrow_mut().written = Some(400.0);
        port.scrolled(400.0);
        assert_eq!(
            port.0.borrow().reader_until,
            0.0,
            "acknowledged writes aren't reader intent"
        );
        port.scrolled(360.0);
        assert!(
            !port.0.borrow().reader_owns(crate::platform::frame::now()),
            "a layout clamp is not reader intent"
        );
        port.interrupt();
        port.scrolled(320.0);
        assert!(port.0.borrow().reader_owns(crate::platform::frame::now()));
    });
    drop(dom);
    assert!(
        !port.0.borrow().alive,
        "retained handles cannot retain a disposed subscription"
    );
}
