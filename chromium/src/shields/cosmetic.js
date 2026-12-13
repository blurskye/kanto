// Runtime.callFunctionOn in kanto.shields. No frame traversal or page bindings.
data => {
    if (window !== top) return;
    const key = Symbol.for("kanto.shields");
    if (data.reset) {
        document[key]?.remove();
        if (!data.url || origin === "null") return;
        const expected = new URL(data.url);
        if (expected.origin !== origin || expected.pathname !== location.pathname ||
            expected.search !== location.search) return;

        const sheet = new CSSStyleSheet();
        const seen = new Set();
        let observer, idle;
        const remove = () => {
            observer?.disconnect();
            cancelIdleCallback(idle);
            removeEventListener("pagehide", remove);
            document.adoptedStyleSheets = document.adoptedStyleSheets.filter(s => s !== sheet);
            delete document[key];
        };
        document[key] = {sheet, seen, revision: data.revision, remove};
        addEventListener("pagehide", remove, {once: true});
        document.adoptedStyleSheets.push(sheet);

        if (data.generic) {
            const tokens = new Set();
            const pending = new Map();
            let walker, visited = 0;
            const schedule = (node, subtree = true) => {
                if (pending.size < 2048) pending.set(node, subtree || pending.get(node));
                idle ??= requestIdleCallback(scan, {timeout: 200});
            };
            function scan() {
                idle = undefined;
                const classes = [], ids = [];
                let bytes = 0;
                function add(value, list) {
                    if (!value || value.length > 256 || bytes >= 60000 || classes.length + ids.length >= 512) return;
                    const tag = (list === ids ? "#" : ".") + value;
                    if (tokens.has(tag)) return;
                    tokens.add(tag);
                    bytes += 6 * value.length + 3; // upper bound for JSON escaping
                    list.push(value);
                }
                for (let i = 0; i < 512 && tokens.size < 8192 && visited < 50000; i++) {
                    if (bytes >= 60000 || classes.length + ids.length >= 512) break;
                    let node = walker?.nextNode();
                    if (!node) {
                        walker = undefined;
                        if (!pending.size) break;
                        const [root, subtree] = pending.entries().next().value;
                        node = root;
                        pending.delete(node);
                        if (!node.isConnected) continue;
                        if (subtree) walker = document.createTreeWalker(node, NodeFilter.SHOW_ELEMENT);
                    }
                    visited++;
                    if (node.nodeType !== Node.ELEMENT_NODE) continue;
                    add(node.getAttribute("id"), ids);
                    const names = node.getAttribute("class");
                    if (names) for (const name of names.slice(0, 4096).split(/\s+/, 128)) add(name, classes);
                }
                if (bytes) kantoShieldsTokens(JSON.stringify([data.revision, classes, ids]));
                if (tokens.size >= 8192 || visited >= 50000) {
                    observer.disconnect();
                    pending.clear();
                    walker = undefined;
                } else if (walker || pending.size) {
                    idle = requestIdleCallback(scan, {timeout: 200});
                }
            }
            observer = new MutationObserver(records => {
                for (const record of records) {
                    if (record.type === "attributes") schedule(record.target, false);
                    else for (const node of record.addedNodes) {
                        if (node.nodeType === Node.ELEMENT_NODE) schedule(node);
                        if (pending.size >= 2048) break;
                    }
                    if (pending.size >= 2048) break;
                }
            });
            observer.observe(document, {subtree: true, childList: true, attributeFilter: ["class", "id"]});
            schedule(document);
        }
    }
    const state = document[key];
    if (!state || state.revision !== data.revision) return;
    for (const selector of data.selectors) {
        if (state.seen.size >= 8192) break;
        if (state.seen.has(selector)) continue;
        state.seen.add(selector);
        // Parse as a selector only. Invalid input leaves the inert selector;
        // no subscription text ever becomes a declaration or an at-rule.
        const index = state.sheet.insertRule(":not(*) { display: none !important }", state.sheet.cssRules.length);
        state.sheet.cssRules[index].selectorText = selector;
    }
}