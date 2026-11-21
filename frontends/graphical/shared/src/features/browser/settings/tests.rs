use super::*;

fn profile(id: &str, name: &str) -> SavedBrowserProfile {
    SavedBrowserProfile {
        id: id.into(),
        name: name.into(),
    }
}

fn roster() -> BrowserProfiles {
    BrowserProfiles {
        revision: 1,
        profiles: vec![
            profile("sandbox", "sandbox"),
            profile("p-notes", "reading notes"),
        ],
        default_profile: "sandbox".into(),
        agent_profile: None,
    }
}

#[test]
fn every_profile_operation_is_pending_until_receipt_and_keeps_saved_values_on_failure() {
    let baseline = roster();
    let cases = [
        (
            Change::Roster(BrowserProfileChange::Create {
                name: "writing".into(),
            }),
            "Couldn't add the profile. Try again.",
        ),
        (
            Change::Roster(BrowserProfileChange::SetDefault {
                id: "p-notes".into(),
            }),
            "Couldn't change the default profile. Try again.",
        ),
        (
            Change::Roster(BrowserProfileChange::SetAgent {
                id: Some("p-notes".into()),
            }),
            "Couldn't change the agent profile. Try again.",
        ),
        (
            Change::Grant("p-notes".into(), BrowserGrant::ReadOnly),
            "Couldn't change agent access. Try again.",
        ),
    ];
    for (change, failure) in cases {
        let mut model = Model {
            roster: Some(baseline.clone()),
            grants: BTreeMap::from([("p-notes".into(), BrowserGrant::None)]),
            ..Model::default()
        };
        assert_eq!(model.begin(change.clone()), Some(1));
        assert_eq!(model.begin(change.clone()), None);
        assert_eq!(model.roster.as_ref(), Some(&baseline));
        model.finish(None);
        assert_eq!(model.error, Some(failure));
        assert!(model.pending.is_none());
        assert_eq!(model.roster.as_ref(), Some(&baseline));
        assert_eq!(model.grants["p-notes"], BrowserGrant::None);

        model.begin(change.clone());
        let mut saved = baseline.clone();
        saved.revision = 2;
        let receipt = match change {
            Change::Roster(BrowserProfileChange::Create { name }) => {
                saved.profiles.push(profile("p-writing", &name));
                Saved::Roster(saved.clone())
            }
            Change::Roster(BrowserProfileChange::SetDefault { id }) => {
                saved.default_profile = id;
                Saved::Roster(saved.clone())
            }
            Change::Roster(BrowserProfileChange::SetAgent { id }) => {
                saved.agent_profile = id;
                Saved::Roster(saved.clone())
            }
            Change::Grant(id, grant) => Saved::Grant(id, grant),
            _ => unreachable!(),
        };
        sort_profiles(&mut saved);
        let is_grant = matches!(&receipt, Saved::Grant(..));
        model.finish(Some(receipt));
        assert!(model.pending.is_none() && model.error.is_none());
        assert_eq!(
            model.roster.as_ref(),
            Some(if is_grant { &baseline } else { &saved })
        );
        assert_eq!(
            model.grants["p-notes"],
            if is_grant {
                BrowserGrant::ReadOnly
            } else {
                BrowserGrant::None
            }
        );
    }
}

#[test]
fn settings_use_the_saved_names_and_disable_both_layouts_during_a_change() {
    fn desktop() -> Element {
        let model =
            use_signal(|| fixture(Some(Change::Grant("p-notes".into(), BrowserGrant::Full))));
        rsx! { DesktopBrowserView { model, change: |_| {}, current: true } }
    }
    fn phone() -> Element {
        let model = use_signal(|| {
            fixture(Some(Change::Roster(BrowserProfileChange::SetAgent {
                id: None,
            })))
        });
        rsx! { phone::PhoneBrowserView { model, change: |_| {}, current: true } }
    }
    fn fixture(pending: Option<Change>) -> Model {
        let mut roster = roster();
        roster.agent_profile = Some("p-notes".into());
        Model {
            roster: Some(roster),
            pending,
            ..Default::default()
        }
    }
    for scene in [desktop as fn() -> Element, phone] {
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for text in [
            "Sandbox",
            "Reading notes",
            "Add profile",
            "Agent profile",
            "disabled",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        assert!(!html.contains("Personal") && !html.contains("Password"));
    }
}

#[test]
fn roster_display_order_does_not_depend_on_generated_ids_or_default() {
    let mut roster = roster();
    roster.profiles.push(profile("p-00", "Writing"));
    roster.default_profile = "p-00".into();
    sort_profiles(&mut roster);
    let options = agent_options(&roster);
    assert_eq!(
        options
            .iter()
            .map(|option| option.label.as_str())
            .collect::<Vec<_>>(),
        [
            "Sandbox (signed out)",
            "Reading notes",
            "Sandbox",
            "Writing"
        ],
    );
}

#[test]
fn name_formatting_does_not_change_identity_or_overwrite_spelling() {
    assert_eq!(profile_name("pErsonal"), "PErsonal");
    assert_eq!(profile_name("work profile"), "Work profile");
    assert_eq!(agent_options(&roster())[2].value, "p-notes");
}
