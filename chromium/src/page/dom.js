// Runtime.callFunctionOn in the main frame's named isolated world.
(request, limit, namespace) => {
    const {op, selector, text} = request;
    const pageText = () => document.body?.innerText ?? "";
    const rendered = el => {
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && getComputedStyle(el).visibility === "visible";
    };

    function visible(el) {
        while (rendered(el)) {
            if (el.ownerDocument === document) return true;
            el = el.ownerDocument.defaultView?.frameElement;
            if (!el) return false;
        }
        return false;
    }

    // Keep identity on this document, never in attributes or page-owned JS.
    // A replacement control at the same CSS path must not inherit a ref.
    const key = Symbol.for("kanto.refs");
    // A node in an old iframe document can still be connected to that
    // document. Verify each live embedding before resolving an old ref.
    function attached(node) {
        if (!node?.isConnected) return false;
        for (let doc = node.ownerDocument; doc !== document;) {
            const frame = doc.defaultView?.frameElement;
            if (!frame?.isConnected || frame.contentDocument !== doc) return false;
            doc = frame.ownerDocument;
        }
        return true;
    }

    function resolve() {
        if (!/^@e\d+$/.test(selector)) return document.querySelector(selector);
        const el = document[key]?.nodes.get(selector);
        if (!attached(el)) {
            throw new Error("Stale element reference; take another snapshot");
        }
        return el;
    }

    if (op === "wait_for") {
        if (text != null) return pageText().includes(text);
        if (/^@e\d+$/.test(selector)) return visible(resolve());
        return Array.prototype.some.call(document.querySelectorAll(selector), visible);
    }
    if (op === "read_selection") {
        // Chromium's window selection can include the active text field.
        let active = document.activeElement;
        while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
        if (active?.matches("input,textarea")) return "";
        const quote = getSelection()?.toString() ?? "";
        return quote.length > limit ? null : quote.toWellFormed();
    }
    if (op === "read" || op === "snapshot") {
        const needle = request.find?.toLowerCase();
        let output = "";
        function line(value) {
            if (needle && !value.toLowerCase().includes(needle)) return false;
            if (output) output += "\n";
            output += value;
            return true;
        }
        if (op === "snapshot") {
            snapshot(line, () => output.length > limit);
        } else if (needle) {
            for (const value of pageText().split(/\r?\n/)) {
                line(value);
                if (output.length > limit) break;
            }
        } else {
            output = pageText();
        }
        if (needle && !output) return "[no matching lines]";
        // Bound transport in code units. Rust applies the exact UTF-8 byte cap.
        return output.slice(0, limit + 1).toWellFormed();
    }
    if (op === "wheel") {
        const x = Math.floor(innerWidth / 2), y = Math.floor(innerHeight / 2);
        return {x, y};
    }

    const el = resolve();
    if (!el) throw new Error("Selector did not match an element");
    if (!visible(el)) throw new Error("Element is not visible");
    if (op !== "hover" && el.matches(':disabled,[aria-disabled="true"]')) {
        throw new Error("Element is disabled");
    }
    if (op === "click" || op === "hover") {
        el.scrollIntoView({block: "center", inline: "nearest", behavior: "instant"});
        const view = el.ownerDocument.defaultView;
        for (const r of el.getClientRects()) {
            const left = Math.max(0, r.left), right = Math.min(view.innerWidth, r.right);
            const top = Math.max(0, r.top), bottom = Math.min(view.innerHeight, r.bottom);
            if (left >= right || top >= bottom) continue;
            const point = hitPoint(el, (left + right) / 2, (top + bottom) / 2);
            if (point) return point;
        }
        throw new Error("Element is covered or outside the viewport");
    }

    if (op === "select") {
        if (!el.matches("select")) throw new Error("Expected a select element");
        const option = Array.from(el.options).find(o => o.value === request.value && !o.matches(":disabled"));
        if (!option) throw new Error("No enabled option with that value");
        el.focus();
        el.selectedIndex = option.index;
    } else if (op === "fill") {
        if (el.readOnly) throw new Error("Field is read-only");
        if (el.isContentEditable) {
            el.focus();
            el.textContent = text;
            el.ownerDocument.getSelection().collapse(el, el.childNodes.length);
        } else {
            if (!el.matches("input,textarea") || /^(file|checkbox|radio|submit|reset|button|image|range|color)$/.test(el.type)) {
                throw new Error("Expected an editable field");
            }
            el.focus();
            el.value = text;
            if (text && !el.value) throw new Error("Invalid value for this field");
            if (el.selectionStart != null) el.setSelectionRange(el.value.length, el.value.length);
        }
    } else {
        throw new Error("Unknown DOM operation");
    }
    el.dispatchEvent(op === "fill"
        ? new InputEvent("input", {bubbles: true, composed: true, inputType: "insertText", data: text})
        : new Event("input", {bubbles: true, composed: true}));
    el.dispatchEvent(new Event("change", {bubbles: true}));
    return null;

    // CDP takes top-level viewport coordinates. Check the actual hit in
    // each shadow tree and document, including overlays on the outer page.
    function hitPoint(node, x, y) {
        for (;;) {
            const doc = node.ownerDocument;
            let hit = doc.elementFromPoint(x, y);
            while (!node.contains(hit)) {
                const inner = hit?.shadowRoot?.elementFromPoint(x, y);
                if (!inner || inner === hit) return null;
                hit = inner;
            }
            if (doc === document) return {x, y};
            const frame = doc.defaultView.frameElement;
            // Don't guess an affine mapping for a transformed frame.
            for (let p = frame; p; p = p.parentElement ?? p.getRootNode().host) {
                const style = getComputedStyle(p);
                if (style.transform !== "none" || style.scale !== "none" ||
                    style.rotate !== "none" || Number(style.zoom) !== 1) {
                    throw new Error("Cannot target a transformed iframe");
                }
            }
            const rect = frame.getBoundingClientRect();
            const style = getComputedStyle(frame);
            x += rect.left + frame.clientLeft + parseFloat(style.paddingLeft);
            y += rect.top + frame.clientTop + parseFloat(style.paddingTop);
            node = frame;
        }
    }

    function snapshot(line, full) {
        const root = selector == null ? document.body ?? document.documentElement : resolve();
        const refs = document[key] ??= {
            ids: new WeakMap(), nodes: new Map(),
        };
        // The 32 KiB response cap fits far fewer than 10,000 rows. Count
        // only emitted rows: a filtered scan may skip millions of nodes.
        let next = 1;
        for (const [ref, node] of refs.nodes) {
            if (!attached(node)) refs.nodes.delete(ref);
        }
        const clean = value => value.replace(/\s+/g, " ").trim();
        if (document.title) line(`Page: ${clean(document.title)}`);
        line(`URL: ${location.href}`);
        if (!root) return;
        if (selector != null && root.ownerDocument !== document &&
            !visible(root.ownerDocument.defaultView.frameElement)) return;

        const controls = [
            "a[href]", "button", "input", "textarea", "select", "summary", "iframe",
            "[onclick]", '[tabindex]:not([tabindex="-1"])', '[contenteditable]:not([contenteditable="false"])',
            ...["button","checkbox","combobox","link","listbox","menuitem","option","radio",
                "searchbox","slider","spinbutton","switch","tab","textbox","treeitem"]
                .map(role => `[role="${role}"]`),
        ].join(",");
        const query = request.interactive ? controls
            : controls + ",h1,h2,h3,h4,h5,h6,p,li,label,main,nav,article,section,table,form,img[alt],[role]";
        function describe(node) {
            // The scanner checks each ancestor iframe once when entering.
            if (!rendered(node)) return;
            const tag = node.localName;
            let role = node.getAttribute("role");
            if (!role && tag === "input") {
                role = /^(submit|button|reset|image)$/.test(node.type) ? "button"
                    : ({radio:"radio", checkbox:"checkbox", range:"slider", number:"spinbutton", search:"searchbox"})[node.type] || "textbox";
            }
            role ||= ({a:"link", textarea:"textbox", select:"combobox", summary:"button",
                nav:"navigation", li:"listitem", p:"text"})[tag] || (/^h[1-6]$/.test(tag) ? "heading" : tag);
            const labelled = (node.getAttribute("aria-labelledby") ?? "").split(/\s+/)
                .filter(Boolean).map(id => node.getRootNode().getElementById(id)?.textContent)
                .join(" ").trim();
            const labels = Array.from(node.labels ?? [], label => label.innerText).join(" ").trim();
            const field = node.matches("input,textarea,select");
            const name = clean(labelled || node.getAttribute("aria-label") || labels ||
                node.getAttribute("alt") || (tag === "input" && /^(button|submit|reset)$/.test(node.type) && node.value) ||
                (!field && node.innerText) || node.getAttribute("title") ||
                node.getAttribute("placeholder") || node.getAttribute("name") || "");
            if (!name && !node.matches(controls)) return;
            if (next >= 10000) throw new Error("Too many snapshot controls");
            const ref = refs.ids.get(node) ?? `@e${namespace}${String(next).padStart(4, "0")}`;
            let row = `${ref} [${clean(role)}]`;
            if (name) row += ` ${JSON.stringify(name)}`;
            for (const attr of ["type", "placeholder", "href"]) {
                if (node.hasAttribute(attr)) row += ` ${attr}=${JSON.stringify(node.getAttribute(attr))}`;
            }
            if (node.matches(':disabled,[aria-disabled="true"]')) row += " disabled";
            if (node.checked) row += " checked";
            // A filtered snapshot can scan the entire page. Keep strong
            // references only for controls exposed to a caller.
            if (line(row)) {
                refs.ids.set(node, ref);
                refs.nodes.set(ref, node);
                next++;
            }
        }
        // Walk lazily so the output cap can stop a large page early.
        // Ordinary CSS remains document-scoped. Nested controls can be
        // addressed without selector extensions by using their returned refs.
        function visit(node, depth) {
            if (node.matches(query)) describe(node);
            if (depth >= 16 || full()) return;
            if (node.shadowRoot) scan(node.shadowRoot, depth + 1);
            if (node.localName === "iframe" && visible(node)) {
                // contentDocument is null across origins and in opaque sandboxes.
                const body = node.contentDocument?.body;
                if (body) scan(body, depth + 1);
            }
        }
        function scan(scope, depth) {
            const walker = document.createTreeWalker(scope, NodeFilter.SHOW_ELEMENT);
            while (!full() && walker.nextNode()) visit(walker.currentNode, depth);
        }
        visit(root, 0);
        scan(root, 0);
    }
}
