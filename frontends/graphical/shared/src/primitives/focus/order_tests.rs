use super::*;

fn state() -> State {
    let mut state = State::default();
    // Header and icon-row children mount after the body's direct inputs.
    for (id, chain, tab) in [
        (1, vec![1], false),
        (2, vec![1, 2], false),
        (3, vec![1, 2, 3], false),
        (4, vec![1, 2, 4], false),
        (5, vec![1, 2, 4, 5], false),
        (6, vec![1, 2, 4, 6], true),
        (7, vec![1, 2, 4, 7], true),
        (8, vec![1, 2, 3, 8], true),
        (9, vec![1, 2, 3, 9], true),
        (10, vec![1, 2, 4, 5, 10], true),
        (11, vec![1, 2, 4, 5, 11], true),
        (12, vec![1, 12], true),
    ] {
        state.nodes.insert(
            id,
            Node {
                element: None,
                chain,
                name: id.to_string(),
                label: String::new(),
                editable: false,
                autofocus: false,
                disabled: false,
                tab,
            },
        );
    }
    state
}

#[test]
fn tab_traverses_nested_branches_instead_of_mount_allocation_order() {
    let state = state();
    assert_eq!(state.tab_order(2), vec![8, 9, 10, 11, 6, 7]);
    let mut reverse = state.tab_order(2);
    reverse.reverse();
    assert_eq!(reverse, vec![7, 6, 11, 10, 9, 8]);
}

#[test]
fn tab_keeps_disabled_ancestor_and_modal_scope_guards() {
    let mut state = state();
    state.nodes.get_mut(&5).unwrap().disabled = true;
    state.nodes.get_mut(&9).unwrap().disabled = true;
    assert_eq!(state.tab_order(2), vec![8, 6, 7]);
    assert_eq!(state.tab_order(3), vec![8]);
    state.nodes.remove(&6);
    assert_eq!(state.tab_order(2), vec![8, 7]);
}
