// node --test chromium/src/page/dom.test.mjs
// Exercise the exact CDP function in separate document realms. Layout, real
// input delivery and foreground preservation are covered by browser_parallel_tabs.py.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import test from "node:test";
import {runInNewContext} from "node:vm";

const script = readFileSync(new URL("./dom.js", import.meta.url), "utf8");

let sequence = 0;
function fixture(name) {
    const controls = [];
    const document = {
        title: name,
        body: {
            innerText: "",
            matches: () => false,
            querySelectorAll: () => controls,
        },
        createTreeWalker: root => {
            const nodes = root.querySelectorAll("*").values();
            return {nextNode() { return this.currentNode = nodes.next().value; }};
        },
        querySelector: selector => controls.find(node => node.id === selector),
        getElementById: () => null,
    };
    const execute = runInNewContext(`(${script})`, {
        document, NodeFilter: {SHOW_ELEMENT: 1}, location: {href: `https://example.org/${name}`},
        getComputedStyle: () => ({visibility: "visible"}),
    });
    function button(id, innerText) {
        return {
            id, innerText, localName: "button", ownerDocument: document, isConnected: true,
            matches: query => query.split(",").includes("button"),
            getBoundingClientRect: () => ({width: 30, height: 16}),
            getAttribute: () => null,
            hasAttribute: () => false,
            querySelectorAll: () => [],
        };
    }
    controls.push(button("#save", `Save ${name}`));
    return {
        controls, document, button,
        snapshot: options => execute({op: "snapshot", interactive: true, ...options}, 32768, String(++sequence)),
        read: find => execute({op: "read", find}, 32768),
    };
}

test("ref follows the same node across filtering, reordering, and another document", () => {
    const a = fixture("amber"), b = fixture("indigo");
    const row = a.snapshot({find: "save"});
    const [, ref] = row.match(/^(@e\d+) \[button\] "Save amber"$/);
    assert.match(b.snapshot(), /Save indigo/);
    assert.throws(() => b.snapshot({selector: ref}), /Stale element/);
    const replacement = fixture("amber");
    assert.match(replacement.snapshot(), /Save amber/);
    assert.throws(() => replacement.snapshot({selector: ref}), /Stale element/);
    a.controls.unshift(a.button("#extra", "Other action"));
    a.snapshot();
    assert.equal(a.snapshot({selector: "#save", find: "SAVE"}), row);
    a.controls[1].innerText = "Changed";
    assert.equal(a.snapshot({selector: ref, find: "changed"}), `${ref} [button] "Changed"`);

    a.controls[1].isConnected = false;
    a.controls[1] = a.button("#save", "Changed");
    assert.throws(() => a.snapshot({selector: ref}), /Stale element/);
    assert.doesNotMatch(a.snapshot({find: "changed"}), new RegExp(`^${ref} `));
    assert.throws(() => a.snapshot({selector: ref}), /Stale element/);
});

test("find reaches later lines and controls beyond the output cap", () => {
    const page = fixture("amber");
    const long = "x".repeat(40000);
    page.document.body.innerText = `${long}\nRecord amber`;
    assert.equal(page.read("record"), "Record amber");
    assert.equal(page.read("absent"), "[no matching lines]");
    page.controls.unshift(page.button("#large", long));
    assert.match(page.snapshot({find: "save"}), /^@e\d+ \[button\] "Save amber"$/);
});
