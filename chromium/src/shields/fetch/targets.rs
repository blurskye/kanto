//! Install Fetch only on out-of-process frames. Blink can pause workers
//! and worklets before the browser filters target types, so we must receive
//! their startup notifications too. Resume and detach them immediately.
use super::{web, Cdp, Page, Shared, DEADLINE, MAX_FRAMES};
use anyhow::Result;
use serde_json::{json, Value};
use tokio::time::timeout;

pub(super) struct Child {
    parent: String,
    pub(super) target: String,
    pub origin: Option<String>,
}

impl Page {
    pub(super) fn owns(&self, session: &str) -> bool {
        self.targets.contains_key(session)
    }

    fn attached(&mut self, parent: &str, session: &str, info: &Value) -> bool {
        let Some(id) = info["targetId"].as_str() else {
            return false;
        };
        if self.targets.len() >= MAX_FRAMES || self.owns(session) {
            return false;
        }
        // A response-throttled OOPIF can have an empty TargetInfo URL.
        // Its first XHR can precede the renderer's frameNavigated event.
        let pending = self
            .children
            .get_mut(id)
            .and_then(|f| f.navigating_to.take());
        let origin = origin(info)
            .or_else(|| pending.filter(|_| info["url"] == ""))
            .or_else(|| self.targets.get(parent)?.origin.clone());
        self.targets.insert(
            session.into(),
            Child {
                parent: parent.into(),
                target: id.into(),
                origin,
            },
        );
        true
    }

    fn detached(&mut self, session: &str) {
        // A parent disappearing also retires nested targets, even if their
        // individual detach events never make it out of the dying session.
        if self.targets.remove(session).is_none() {
            return;
        }
        let mut removed = vec![session.to_owned()];
        while let Some(parent) = removed.pop() {
            self.targets.retain(|id, child| {
                if child.parent != parent {
                    return true;
                }
                removed.push(id.clone());
                false
            });
        }
    }

    pub(super) fn child_frame(&mut self, session: &str, method: &str, params: &Value) {
        if method == "Page.frameNavigated" {
            let frame = &params["frame"];
            if let Some(child) = self.targets.get_mut(session) {
                if frame["id"] == child.target {
                    child.origin = origin(frame);
                }
            }
            // A remote frame's local root is never the tab's main frame.
            if frame["parentId"].is_null() {
                return;
            }
        }
        self.frame(method, params);
    }
}

fn origin(info: &Value) -> Option<String> {
    web(info["url"].as_str()?).map(|u| u.origin().ascii_serialization())
}

pub(super) fn attach(state: &Shared, parent: &str, session: &str, info: &Value) -> bool {
    state.lock().pages.iter_mut().any(|(id, page)| {
        (id == parent || page.owns(parent)) && page.attached(parent, session, info)
    })
}

pub(super) fn detach(state: &Shared, session: &str) {
    for page in state.lock().pages.values_mut() {
        page.detached(session);
    }
}

pub(super) fn changed(state: &Shared, parent: &str, info: &Value) {
    let Some(source) = origin(info) else { return };
    for page in state.lock().pages.values_mut() {
        for child in page.targets.values_mut() {
            if child.parent == parent && info["targetId"] == child.target {
                child.origin = Some(source);
                return;
            }
        }
    }
}

pub(super) async fn watch(cdp: &Cdp, session: &str, enable: bool) -> Result<()> {
    let params = if enable {
        json!({"autoAttach":true, "waitForDebuggerOnStart":true, "flatten":true,
               "filter":[{"type":"iframe"},{"type":"worker"},{"type":"worklet"}]})
    } else {
        json!({"autoAttach":false, "waitForDebuggerOnStart":false, "flatten":true})
    };
    timeout(
        DEADLINE,
        cdp.call(Some(session), "Target.setAutoAttach", params),
    )
    .await??;
    Ok(())
}

// Never block the Fetch pump on target initialization. Even unsupported
// targets must leave their startup pause. Dropping a session also releases
// its throttles, including when the interception queue needs resyncing.
pub(super) async fn start(
    cdp: Cdp,
    parent: String,
    session: String,
    accepted: bool,
    waiting: bool,
) -> bool {
    let setup = async {
        super::intercept(&cdp, &session).await?;
        cdp.call(Some(&session), "Page.enable", json!({})).await?;
        // Auto-attach covers direct descendants only.
        watch(&cdp, &session, true).await?;
        Ok::<_, anyhow::Error>(())
    };
    let ready = accepted && matches!(timeout(DEADLINE, setup).await, Ok(Ok(())));
    // A worker has no Fetch handler. Let its script start, including when
    // its parent is still being initialized or has reached the frame limit.
    let resumed = !waiting
        || matches!(
            timeout(
                DEADLINE,
                cdp.call(Some(&session), "Runtime.runIfWaitingForDebugger", json!({}))
            )
            .await,
            Ok(Ok(_))
        );
    if ready && resumed {
        return true;
    }
    match timeout(
        DEADLINE,
        cdp.call(
            Some(&parent),
            "Target.detachFromTarget",
            json!({"sessionId":session}),
        ),
    )
    .await
    {
        Ok(Ok(_)) => true,
        Ok(Err(error)) => gone(&error),
        Err(_) => false,
    }
}

pub(super) fn gone(error: &anyhow::Error) -> bool {
    let message = error.to_string();
    message.contains("Session with given id not found")
        || message.contains("No session with given id")
        || message.contains("Target closed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shields::{fetch::decide, filters, Level, Policy};

    #[test]
    fn first_request_on_a_swapped_frame_uses_the_redirect_destination() {
        let shared = Shared::default();
        let mut matcher = filters::Matcher::default();
        let mut state = shared.lock();
        state.settings(
            Policy::parse(&json!({"adblock":"standard"})).unwrap(),
            filters::custom(&json!(["||ads.test^$domain=video.test"])),
        );
        let mut page = Page::new(
            &json!({"frame":{"id":"top","url":"https://news.test/"}}),
            "",
        )
        .unwrap();
        page.frame(
            "Page.frameAttached",
            &json!({"frameId":"remote","parentFrameId":"top"}),
        );
        state.pages.insert("tab".into(), page);
        drop(state);
        for url in ["https://redirect.test/", "https://video.test/"] {
            let document =
                json!({"frameId":"remote","resourceType":"Document","request":{"url":url}});
            assert!(decide(&shared, &mut matcher, "tab", &document).is_none());
        }
        let early = json!({"frameId":"remote","resourceType":"XHR","request":{"url":"https://ads.test/promo"}});
        assert!(decide(&shared, &mut matcher, "tab", &early).is_none());
        assert!(attach(
            &shared,
            "tab",
            "frame",
            &json!({"targetId":"remote","url":""})
        ));
        shared.lock().pages.get_mut("tab").unwrap().frame(
            "Page.frameDetached",
            &json!({"frameId":"remote","reason":"swap"}),
        );
        assert!(decide(&shared, &mut matcher, "frame", &early).is_some());
        shared.lock().pages.get_mut("tab").unwrap().child_frame(
            "frame",
            "Page.frameAttached",
            &json!({"frameId":"nested","parentFrameId":"remote"}),
        );
        let nested = json!({"frameId":"nested","resourceType":"Document","request":{"url":"https://ads.test/frame"}});
        assert!(decide(&shared, &mut matcher, "frame", &nested).is_some());
        changed(
            &shared,
            "tab",
            &json!({"targetId":"remote","url":"https://news.test/frame"}),
        );
        assert!(decide(&shared, &mut matcher, "frame", &early).is_none());
    }

    #[test]
    fn nested_targets_follow_owner_policy_and_retire_with_their_document() {
        let shared = Shared::default();
        let mut matcher = filters::Matcher::default();
        let mut state = shared.lock();
        state.settings(
            Policy::parse(
                &json!({"adblock":"off", "adblock_sites":{"news.test":{"level":"aggressive"}}}),
            )
            .unwrap(),
            filters::custom(&json!(["||ads.test^$xmlhttprequest,domain=video.test"])),
        );
        for id in ["left", "right"] {
            state.pages.insert(
                id.into(),
                Page::new(
                    &json!({"frame":{"id":id,"loaderId":"one","url":"https://news.test/"}}),
                    "",
                )
                .unwrap(),
            );
        }
        drop(state);
        let frame = json!({"targetId":"remote","url":"https://video.test/embed"});
        let nested = json!({"targetId":"nested-root","url":""});
        assert!(!attach(&shared, "unknown", "orphan", &nested));
        assert!(attach(&shared, "left", "iframe", &frame));
        assert!(attach(&shared, "iframe", "nested", &nested));
        let request = json!({"resourceType":"Fetch","request":{"url":"https://ads.test/ad"}});
        assert!(decide(&shared, &mut matcher, "right", &request).is_none());
        let (counts, hit) = decide(&shared, &mut matcher, "nested", &request).unwrap();
        counts.record(hit);
        let mut state = shared.lock();
        assert_eq!(state.pages["left"].counts.read(), (1, 0));
        assert_eq!(state.pages["right"].counts.read(), (0, 0));
        let left = state.pages.get_mut("left").unwrap();
        left.child_frame(
            "iframe",
            "Page.frameNavigated",
            &json!({"frame":{"id":"remote","url":"https://video.test/"}}),
        );
        assert_eq!(left.root, "left");
        left.level = Some(Level::Off);
        drop(state);
        assert!(decide(&shared, &mut matcher, "nested", &request).is_none());
        detach(&shared, "iframe");
        assert!(!shared.lock().pages["left"].owns("nested"));
        assert!(attach(&shared, "left", "next", &frame));
        shared.lock().pages.get_mut("left").unwrap().frame(
            "Page.frameNavigated",
            &json!({"frame":{"id":"left","loaderId":"two","url":"https://news.test/"}}),
        );
        assert!(!shared.lock().pages["left"].owns("next"));
    }
}
