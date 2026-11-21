use super::*;
use crate::features::appearance::{DeviceAppearance, Motion};

/// Renders `fixture` once and returns its HTML. Timers are never polled, so
/// this is the first frame.
fn render(fixture: fn() -> Element) -> String {
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

/// Faces that move: motion is not reduced.
fn moving() {
    crate::features::appearance::provide_fixed(DeviceAppearance {
        motion: Motion::Off,
        ..Default::default()
    });
}

fn bots(state: &mut AppState, rows: &[(&str, &str, &str)]) {
    for (id, seed, icon) in rows {
        state.bots.items.push(
            serde_json::from_value(serde_json::json!({
                "id": id, "name": id, "icon": icon, "avatar_seed": seed,
                "instructions": "", "agent_id": "", "provider": "", "model": "",
                "thinking_variant": "", "created_at": 0
            }))
            .unwrap(),
        );
    }
}

#[test]
fn a_seed_draws_its_avatar_shape_colour_eyes_and_felt() {
    let html = render(|| rsx! { BotAvatar { seed: "kanto", size: 44 } });
    let face = bot_face("kanto");
    assert!(
        html.contains(&format!("data-shape=\"{}\"", face.shape.key())),
        "{html}"
    );
    assert!(
        html.contains(&format!("data-eyes=\"{}\"", face.eyes.key())),
        "{html}"
    );
    assert!(
        html.contains(&format!("stop-color=\"{}\"", face.color)),
        "{html}"
    );
    assert!(html.contains(&format!("stop-color=\"{}\"", mix(face.color, 255.0, 0.16))));
    assert!(html.contains(&format!("stop-color=\"{}\"", mix(face.color, 0.0, 0.16))));
    assert!(html.contains(body(face.shape).path));
    let ink = if face.light { "#2a2238" } else { "#fbefdc" };
    assert!(
        html.contains(&format!("class=\"eyes\" fill=\"{ink}\"")),
        "{html}"
    );
    assert!(html.contains("feTurbulence"), "44px faces are felt: {html}");
    assert!(html.contains("--size:44px"));

    // Under 20px the grain turns to mud, so small faces stay flat.
    let small = render(|| rsx! { BotAvatar { seed: "research-companion", size: 16 } });
    let face = bot_face("research-companion");
    assert!(small.contains(&format!("data-shape=\"{}\"", face.shape.key())));
    assert!(!small.contains("feTurbulence"), "{small}");
    assert!(!small.contains("-felt"), "{small}");
}

#[test]
fn reduced_motion_keeps_the_avatar_still_and_moving_faces_blink_out_of_step() {
    // No appearance owner counts as reduced, as everywhere else.
    let still = render(|| rsx! { BotAvatar { seed: "kanto", size: 44, working: true } });
    assert!(still.contains("class=\"bot-avatar still\""), "{still}");
    assert!(!still.contains("animation-delay"), "{still}");
    assert!(
        still.contains("bot-avatar-working"),
        "the badge stays, static"
    );
    assert!(
        STYLE.contains(".bot-avatar.still .bot-avatar-working i { animation:none; opacity:.8; }")
    );

    let html = render(|| {
        moving();
        rsx! { BotAvatar { seed: "kanto", size: 44 } }
    });
    assert!(html.contains("class=\"bot-avatar\""), "{html}");
    let delay = format!("animation-delay:{}s", bot_face("kanto").blink_delay);
    assert_eq!(html.matches(&delay).count(), 2, "{html}");
}

#[test]
fn an_idle_avatar_holds_its_seeded_glance_and_a_working_one_its_busy_glance() {
    let html = render(|| {
        moving();
        rsx! { BotAvatar { seed: "kanto", size: 44 } }
    });
    let idle = idle_glance("kanto", 0, false);
    assert!(
        html.contains(&format!(
            "--gx:{:.3};--gy:{:.3};--lx:0.000;--ly:0.000",
            idle.x, idle.y
        )),
        "{html}"
    );
    assert!(GLANCES.contains(&(idle.x, idle.y)));

    let busy = render(|| {
        moving();
        rsx! { BotAvatar { seed: "kanto", size: 44, working: true, attention: true } }
    });
    assert!(busy.contains("--gx:0.450;--gy:-0.550"), "{busy}");
    assert!(busy.contains("class=\"bot-avatar attention\""), "{busy}");
    assert!(
        busy.contains(
            "<span class=\"bot-avatar-working\" title=\"Working\"><i></i><i></i><i></i></span>"
        ),
        "{busy}"
    );

    // Each bot waits its own 3 to 7 seconds and never repeats a glance.
    for step in 0..50 {
        let wait = glance_wait("kanto", step);
        assert!((3000..7000).contains(&(wait.as_millis() as u64)));
        assert!((1..GLANCES.len() as u64).contains(&glance_jump("kanto", step)));
    }
    assert_ne!(
        glance_wait("kanto", 0),
        glance_wait("research-companion", 0)
    );
}

#[test]
fn the_avatar_gaze_reaches_full_travel_about_one_avatar_away() {
    let rect = (100.0, 100.0, 44.0, 44.0);
    // Far right: full travel.
    assert_eq!(aim(rect, (400.0, 122.0)), Point { x: 1.0, y: 0.0 });
    // Close by: scaled by the reach, 0.8 of the avatar's width.
    let near = aim(rect, (132.0, 122.0));
    assert!(
        (near.x - 10.0 / 35.2).abs() < 1e-9 && near.y == 0.0,
        "{near:?}"
    );
    // A tiny avatar still has a 20px reach.
    let tiny = aim((0.0, 0.0, 16.0, 16.0), (8.0, 18.0));
    assert!((tiny.y - 0.5).abs() < 1e-9, "{tiny:?}");
}

#[test]
fn every_avatar_eye_style_is_open_at_rest() {
    for style in EyeStyle::ALL {
        let (left, right, _) = eyes(style);
        for eye in [left, right] {
            let (width, height) = eye.size();
            assert!(height >= width, "{style:?}");
        }
    }
    assert_eq!(mix("#f7891f", 255.0, 0.16), "#f89c43");
    assert_eq!(mix("#f7891f", 0.0, 0.16), "#cf731a");
}

#[test]
fn a_bots_stored_seed_draws_its_avatar_and_a_picture_wins() {
    let html = render(|| {
        let app = use_signal(|| {
            let mut state = AppState::default();
            bots(
                &mut state,
                &[
                    ("a", "seed-a", "agent"),
                    ("b", "seed-b", "data:image/png;base64,AAAA"),
                    ("c", "", ""),
                ],
            );
            state
        });
        use_context_provider(|| app);
        rsx! {
            BotAvatar { id: "a", size: 44 }
            BotAvatar { id: "b", size: 44 }
            BotAvatar { id: "c", size: 44 }
            BotAvatar { seed: "given", id: "a", size: 44 }
            BotAvatar { seed: "kanto", picture: "data:image/svg+xml;base64,AAAA", size: 44 }
        }
    });
    let shapes: Vec<&str> = html
        .split("data-shape=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    let want: Vec<&str> = ["seed-a", "c", "given", "kanto"]
        .iter()
        .map(|seed| bot_face(seed).shape.key())
        .collect();
    assert_eq!(shapes, want, "{html}");
    assert!(
        html.contains("<span class=\"bot-avatar-picture\"><img src=\"data:image/png;base64,AAAA\""),
        "{html}"
    );
    assert_eq!(
        html.matches("<svg").count(),
        4,
        "the pictured bot draws no face: {html}"
    );
    assert!(
        !html.contains("image/svg+xml\""),
        "only bounded raster pictures show"
    );
}

#[test]
fn a_group_avatar_cluster_sizes_its_faces() {
    assert_eq!(cluster_face(44, 2), 27);
    assert_eq!(cluster_face(44, 4), 22);
    assert_eq!(cluster_face(16, 2), 10);
    let html = render(|| {
        rsx! {
            BotCluster { ids: vec!["a".into(), "b".into()], size: 44 }
            BotCluster { ids: (0..6).map(|n| n.to_string()).collect(), size: 44 }
        }
    });
    assert!(
        html.contains("data-count=\"2\" style=\"--size:44px;--mini:27px\""),
        "{html}"
    );
    assert!(
        html.contains("data-count=\"4\" style=\"--size:44px;--mini:22px\""),
        "{html}"
    );
    assert_eq!(html.matches("class=\"bot-avatar").count(), 6);
}

#[test]
fn an_avatar_host_marks_its_row() {
    let html = render(|| {
        rsx! {
            AvatarHost { class: "sidebar-bot-row", role: "presentation",
                BotAvatar { seed: "kanto", size: 44 }
            }
        }
    });
    assert!(html.contains("class=\"sidebar-bot-row\""), "{html}");
    assert!(html.contains("role=\"presentation\""), "{html}");
    assert!(html.contains("data-avatar-host=\"true\""), "{html}");
}
