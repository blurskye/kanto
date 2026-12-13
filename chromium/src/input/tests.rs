use super::*;

fn request(bytes: &[u8]) -> Value {
    json!({"id": 19, "op": "input", "data": bytes})
}

fn key(down: bool, modifiers: u8, code: &str, value: &str) -> Value {
    let mut data = vec![
        b'k',
        u8::from(down),
        modifiers,
        1,
        2,
        3,
        4,
        code.len() as u8,
    ];
    data.extend(code.bytes());
    data.push(value.len() as u8);
    data.extend(value.bytes());
    request(&data)
}

fn pointer(op: u8, extra: &[u8]) -> Value {
    let mut data = vec![op];
    data.extend(400.5_f32.to_le_bytes());
    data.extend(300_f32.to_le_bytes());
    data.extend_from_slice(extra);
    data.extend(0x0403_0201_u32.to_le_bytes());
    request(&data)
}

fn command(input: &mut Input, packet: Value) -> Command {
    let (seq, result) = input.translate("tab", &packet, Instant::now()).unwrap();
    assert_eq!(seq, 0x0403_0201);
    result.unwrap()
}

#[test]
fn drags_keep_modifiers_and_the_correct_button_mask() {
    let mut input = Input::default();
    command(&mut input, key(true, 1, "ShiftLeft", "Shift"));
    for (index, name, mask) in [
        (0, "left", 1),
        (1, "middle", 4),
        (2, "right", 2),
        (3, "back", 8),
        (4, "forward", 16),
    ] {
        let (method, press) = command(&mut input, pointer(b'b', &[index, 1]));
        assert_eq!(method, "Input.dispatchMouseEvent");
        assert_eq!(
            press,
            json!({"type":"mousePressed", "x":400.5,"y":300.0,
            "modifiers":8,"button":name,"buttons":mask,"clickCount":1})
        );
        let (_, drag) = command(&mut input, pointer(b'm', &[]));
        assert_eq!(drag["type"], "mouseMoved");
        assert_eq!(drag["buttons"], mask);
        assert_eq!(drag["modifiers"], 8);
        let (_, up) = command(&mut input, pointer(b'b', &[index, 0]));
        assert_eq!(up["type"], "mouseReleased");
        assert_eq!(up["buttons"], 0);
    }
}

#[test]
fn double_click_counts_match_on_press_and_release_then_expire() {
    let mut input = Input::default();
    let start = Instant::now();
    for (ms, expected) in [(0, 1), (100, 2), (1000, 1)] {
        for down in [1, 0] {
            let now = start + Duration::from_millis(ms);
            let (_, result) = input
                .translate("tab", &pointer(b'b', &[0, down]), now)
                .unwrap();
            assert_eq!(result.unwrap().1["clickCount"], expected);
        }
    }
}

#[test]
fn wheel_pixels_are_signed_and_pan_end_is_only_acknowledged() {
    let mut input = Input::default();
    command(&mut input, key(true, 6, "AltRight", "Alt"));
    for phase in 0..=2 {
        let mut data = (-57_f32).to_le_bytes().to_vec();
        data.extend(0.5_f32.to_le_bytes());
        data.push(phase);
        let (method, wheel) = command(&mut input, pointer(b'w', &data));
        assert_eq!(method, "Input.dispatchMouseEvent");
        assert_eq!(
            wheel,
            json!({"type":"mouseWheel", "x":400.5,"y":300.0,
            "deltaX":-57.0,"deltaY":0.5,"buttons":0,"modifiers":3})
        );
    }
    let end = pointer(b'w', &[0, 0, 0, 0, 0, 0, 0, 0, 3]);
    assert_eq!(
        input.translate("tab", &end, Instant::now()).unwrap(),
        (0x0403_0201, None)
    );
}

#[test]
fn physical_keys_repeat_and_shortcuts_never_insert_text() {
    let mut input = Input::default();
    let (method, first) = command(&mut input, key(true, 1, "KeyA", "Å"));
    assert_eq!(method, "Input.dispatchKeyEvent");
    assert_eq!(first["type"], "keyDown");
    assert_eq!(first["text"], "Å");
    assert_eq!(first["windowsVirtualKeyCode"], 65);
    assert_eq!(first["autoRepeat"], false);
    let (_, repeat) = command(&mut input, key(true, 1, "KeyA", "Å"));
    assert_eq!(repeat["autoRepeat"], true);
    let (_, up) = command(&mut input, key(false, 0, "KeyA", "a"));
    assert_eq!(up["type"], "keyUp");
    assert_eq!(up["text"], "");
    for (wire, cdp) in [(2, 2), (4, 1), (8, 4), (9, 12)] {
        let (_, shortcut) = command(&mut input, key(true, wire, "KeyA", "a"));
        assert_eq!(shortcut["type"], "rawKeyDown");
        assert_eq!(shortcut["modifiers"], cdp);
        assert_eq!(shortcut["text"], "");
        assert_eq!(shortcut["autoRepeat"], false);
        command(&mut input, key(false, 0, "KeyA", "a"));
    }
    let (_, enter) = command(&mut input, key(true, 0, "NumpadEnter", "Enter"));
    assert_eq!(enter["text"], "\r");
    assert_eq!(enter["isKeypad"], true);
    assert_eq!(enter["windowsVirtualKeyCode"], 13);
    let (_, backspace) = command(&mut input, key(true, 0, "Backspace", "Backspace"));
    assert_eq!(backspace["type"], "rawKeyDown");
    assert_eq!(backspace["windowsVirtualKeyCode"], 8);
}

#[test]
fn keypad_navigation_and_command_selection_reach_the_editor() {
    let mut input = Input::default();
    let (_, end) = command(&mut input, key(true, 0, "Numpad1", "End"));
    assert_eq!(end["windowsVirtualKeyCode"], 35);
    assert_eq!(end["text"], "");
    assert_eq!(end["isKeypad"], true);
    let (_, select) = command(&mut input, key(true, 9, "ArrowRight", "ArrowRight"));
    assert_eq!(select["modifiers"], 12);
    assert_eq!(select["location"], 0);
    if cfg!(target_os = "macos") {
        assert_eq!(
            select["commands"],
            json!(["moveToEndOfLineAndModifySelection"])
        );
    } else {
        assert!(select.get("commands").is_none());
    }
}

#[test]
fn committed_text_is_inserted_once_without_releasing_physical_keys() {
    let mut input = Input::default();
    let (_, ctrl) = command(&mut input, key(true, 2, "ControlRight", "Control"));
    assert_eq!(ctrl["location"], 2);
    assert_eq!(
        command(&mut input, key(true, 0, "", "🦀")),
        ("Input.insertText", json!({"text":"🦀"}))
    );
    let up = key(false, 0, "", "🦀");
    assert_eq!(
        input.translate("tab", &up, Instant::now()).unwrap(),
        (0x0403_0201, None)
    );
    let (_, mouse) = command(&mut input, pointer(b'm', &[]));
    assert_eq!(mouse["modifiers"], 2);
}

#[test]
fn leave_and_target_switch_clear_drag_and_repeat_state() {
    let mut input = Input::default();
    for leave in [true, false] {
        command(&mut input, key(true, 1, "ShiftLeft", "Shift"));
        command(&mut input, pointer(b'b', &[0, 1]));
        let session = if leave {
            let (seq, result) = input
                .translate("tab", &request(&[b'l', 255, 255, 255, 255]), Instant::now())
                .unwrap();
            assert_eq!(seq, u32::MAX);
            assert_eq!(result.unwrap().1["x"], -1.0);
            "tab"
        } else {
            "other"
        };
        let (_, result) = input
            .translate(session, &pointer(b'm', &[]), Instant::now())
            .unwrap();
        let (_, mouse) = result.unwrap();
        assert_eq!(mouse["modifiers"], 0);
        assert_eq!(mouse["buttons"], 0);
        let (_, result) = input
            .translate(session, &key(true, 1, "ShiftLeft", "Shift"), Instant::now())
            .unwrap();
        assert_eq!(result.unwrap().1["autoRepeat"], false);
    }
}

#[test]
fn malformed_packets_cannot_change_held_state() {
    let mut input = Input::default();
    command(&mut input, pointer(b'b', &[0, 1]));
    let mut trailing = pointer(b'b', &[0, 0]);
    trailing["data"].as_array_mut().unwrap().push(json!(0));
    for invalid in [
        json!({"op":"input","data":[256]}),
        json!({"op":"input","data":"not bytes"}),
        request(&[]),
        request(b"z1234"),
        request(b"l123"),
        request(&[b'm', 0, 0, 192, 127, 0, 0, 0, 0, 1, 2, 3, 4]),
        request(&[b'k', 1, 0, 0, 0, 0, 0, 0, 1, 255]),
        request(&[b'k', 1, 0, 0, 0, 0, 0, 32, 1]),
        key(true, 16, "KeyA", "a"),
        key(true, 0, "", "ab"),
        key(true, 0, &"a".repeat(33), "a"),
        pointer(b'b', &[5, 1]),
        pointer(b'b', &[0, 2]),
        pointer(b'w', &[0, 0, 0, 0, 0, 0, 0, 0, 4]),
        trailing,
    ] {
        assert!(input.translate("tab", &invalid, Instant::now()).is_err());
    }
    let (_, mouse) = command(&mut input, pointer(b'm', &[]));
    assert_eq!(mouse["buttons"], 1);
}
