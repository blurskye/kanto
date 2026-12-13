// Runtime.callFunctionOn in the main frame's named isolated world.
(request, limit) => {
    const {op, selector, text} = request;
    const pageText = () => document.body?.innerText ?? "";
    const visible = el => {
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && getComputedStyle(el).visibility === "visible";
    };

    // Keep identity on this document, never in attributes or page-owned JS.
    // A replacement control at the same CSS path must not inherit a ref.
    const key = Symbol.for("kanto.refs");
    function resolve() {
        if (!/^@e\d+$/.test(selector)) return document.querySelector(selector);
        const el = document[key]?.nodes.get(selector);
        if (!el?.isConnected || el.ownerDocument !== document) {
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
        if (document.activeElement?.matches("input,textarea")) return "";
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
        if (!document.hidden) return {x, y};
        const target = document.elementFromPoint(x, y) ?? document.documentElement;
        const wheel = new WheelEvent("wheel", {
            clientX: x, clientY: y, deltaX: request.dx, deltaY: request.dy,
            bubbles: true, cancelable: true, composed: true, view: window,
        });
        if (!target.dispatchEvent(wheel)) return null;
        // Synthetic wheel events have no default scroll action. Scroll the
        // nearest container that can consume the delta, then the viewport.
        for (let el = target; el; el = el.parentElement) {
            const style = getComputedStyle(el);
            const left = /^(auto|scroll)$/.test(style.overflowX) ? request.dx : 0;
            const top = /^(auto|scroll)$/.test(style.overflowY) ? request.dy : 0;
            if (!left && !top) continue;
            const beforeX = el.scrollLeft, beforeY = el.scrollTop;
            el.scrollBy({left, top, behavior: "instant"});
            if (el.scrollLeft !== beforeX || el.scrollTop !== beforeY) return null;
        }
        window.scrollBy({left: request.dx, top: request.dy, behavior: "instant"});
        return null;
    }

    const el = resolve();
    if (!el) throw new Error("Selector did not match an element");
    if (!visible(el)) throw new Error("Element is not visible");
    if (op !== "hover" && el.matches(':disabled,[aria-disabled="true"]')) {
        throw new Error("Element is disabled");
    }
    if (op === "click" || op === "hover") {
        el.scrollIntoView({block: "center", inline: "nearest", behavior: "instant"});
        for (const r of el.getClientRects()) {
            const left = Math.max(0, r.left), right = Math.min(innerWidth, r.right);
            const top = Math.max(0, r.top), bottom = Math.min(innerHeight, r.bottom);
            if (left >= right || top >= bottom) continue;
            const x = (left + right) / 2, y = (top + bottom) / 2;
            if (!el.contains(document.elementFromPoint(x, y))) continue;
            // Background targets have no presented compositor surface to hit-test.
            // Use the control's standard activation behavior without selecting its tab.
            if (document.hidden && op === "click" && el instanceof HTMLElement) {
                if (el.tabIndex >= 0) el.focus({preventScroll: true});
                el.click();
                return null;
            }
            return {x, y};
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
            getSelection().collapse(el, el.childNodes.length);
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

    function snapshot(line, full) {
        const root = selector == null ? document.body ?? document.documentElement : resolve();
        const refs = document[key] ??= {
            ids: new WeakMap(), nodes: new Map(), next: 1,
        };
        for (const [ref, node] of refs.nodes) {
            if (!node.isConnected || node.ownerDocument !== document) refs.nodes.delete(ref);
        }
        const clean = value => value.replace(/\s+/g, " ").trim();
        if (document.title) line(`Page: ${clean(document.title)}`);
        line(`URL: ${location.href}`);
        if (!root) return;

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
            if (!visible(node)) return;
            const tag = node.localName;
            let role = node.getAttribute("role");
            if (!role && tag === "input") {
                role = /^(submit|button|reset|image)$/.test(node.type) ? "button"
                    : ({radio:"radio", checkbox:"checkbox", range:"slider", number:"spinbutton", search:"searchbox"})[node.type] || "textbox";
            }
            role ||= ({a:"link", textarea:"textbox", select:"combobox", summary:"button",
                nav:"navigation", li:"listitem", p:"text"})[tag] || (/^h[1-6]$/.test(tag) ? "heading" : tag);
            const labelled = (node.getAttribute("aria-labelledby") ?? "").split(/\s+/)
                .map(id => document.getElementById(id)?.textContent).join(" ").trim();
            const labels = Array.from(node.labels ?? [], label => label.innerText).join(" ").trim();
            const field = node.matches("input,textarea,select");
            const name = clean(labelled || node.getAttribute("aria-label") || labels ||
                node.getAttribute("alt") || (tag === "input" && /^(button|submit|reset)$/.test(node.type) && node.value) ||
                (!field && node.innerText) || node.getAttribute("title") ||
                node.getAttribute("placeholder") || node.getAttribute("name") || "");
            if (!name && !node.matches(controls)) return;
            const ref = refs.ids.get(node) ?? `@e${refs.next++}`;
            refs.ids.set(node, ref);
            let row = `${ref} [${clean(role)}]`;
            if (name) row += ` ${JSON.stringify(name)}`;
            for (const attr of ["type", "placeholder", "href"]) {
                if (node.hasAttribute(attr)) row += ` ${attr}=${JSON.stringify(node.getAttribute(attr))}`;
            }
            if (node.matches(":disabled")) row += " disabled";
            if (node.checked) row += " checked";
            // A filtered snapshot can scan the entire page. Keep strong
            // references only for controls exposed to a caller.
            if (line(row)) refs.nodes.set(ref, node);
        }
        if (root.matches(query)) describe(root);
        for (const node of root.querySelectorAll(query)) {
            if (full()) break;
            describe(node);
        }
    }
}
