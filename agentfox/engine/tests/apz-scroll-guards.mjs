// Native streamed APZ smoke. Drive the compositor's virtual touchpad, the
// same path used by a Linux live viewer.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

export async function checkScrollGuards(call, context, { check, sleep, scrollY }) {
  async function open(html) {
    await call("browsingContext.navigate", {
      context, url: "data:text/html," + encodeURIComponent(html), wait: "complete",
    });
  }

  async function evaluate(expression) {
    const result = await call("script.evaluate", {
      expression, target: { context }, awaitPromise: false, resultOwnership: "none",
    });
    check(result.type === "success", JSON.stringify(result));
    return result.result.value;
  }

  async function pan() {
    const injector = spawn(process.env.AGENTFOX_SCROLL_GUARD_INPUT, [process.env.XDG_RUNTIME_DIR], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    const answers = createInterface({ input: injector.stdout })[Symbol.asyncIterator]();
    async function send(line) {
      injector.stdin.write(JSON.stringify(line) + "\n");
      const answer = await answers.next();
      check(!answer.done && JSON.parse(answer.value).ok, `input failed: ${answer.value}`);
    }
    try {
      await evaluate(`(() => {
        window.scrollGuardPointerReady = false;
        addEventListener("pointermove", () => {
          window.scrollGuardPointerReady = true;
        }, { once: true });
        return true;
      })()`);
      await send({area: {x: 0, y: 0, width: 1000, height: 1000, windowWidth: 1000, windowHeight: 1000}});
      // The injector acknowledges writing to Wayland. Wait for delivery to
      // the new document before starting the single gesture under test.
      let pointerReady = false;
      const deadline = Date.now() + 4_000;
      for (let sample = 0; Date.now() < deadline; sample++) {
        await send({event: {kind: "move", x: sample % 2 === 0 ? 0.45 : 0.5, y: 0.5}});
        await sleep(50);
        pointerReady = await evaluate("window.scrollGuardPointerReady");
        if (pointerReady) break;
      }
      check(pointerReady, "the new document did not receive virtual pointer motion");
      for (let sample = 0; sample < 6; sample++) {
        await send({event: {kind: "wheel", x: 0.5, y: 0.5, dx: 0, dy: 42, notch: false}});
        await sleep(20);
      }
      await send({release: true});
    } finally {
      injector.stdin.end();
    }
    await sleep(1050);
  }

  await open(`<!doctype html><style>
    html { overscroll-behavior: none }
    body { margin: 0; height: 3800px }
    #linked { position: absolute; top: 0; background: orange; width: 100px; height: 40px }
    #clip { position: fixed; left: 120px; top: 0; width: 80px; height: 40px; overflow: hidden }
    #wide { width: 160px; height: 40px; background: green }
  </style>
  <div id="linked"></div><div id="clip"><div id="wide"></div></div>
  <script>
    let events = 0;
    addEventListener("scroll", () => {
      linked.style.top = scrollY + "px";
      events++;
    });
  </script>`);
  await pan();
  const linked = JSON.parse(await evaluate(`JSON.stringify({
      scroll: scrollY, events, top: linked.getBoundingClientRect().top,
      inside: document.elementFromPoint(190, 20)?.id,
      outside: document.elementFromPoint(205, 20)?.id
  })`));
  check(linked.scroll > 100 && linked.events > 0, `linked page must scroll: ${JSON.stringify(linked)}`);
  check(Math.abs(linked.top) <= 1, `linked element moved off its pinned position: ${JSON.stringify(linked)}`);
  check(linked.inside === "wide" && linked.outside !== "wide", `clip leaked hit-testing: ${JSON.stringify(linked)}`);

  await open(`<!doctype html><style>
    html { scroll-snap-type: y mandatory; overscroll-behavior: none }
    body { margin: 0 }
    section { scroll-snap-align: start; height: 360px }
    section:nth-child(odd) { background: #f4d4ac }
  </style>${"<section>Snap</section>".repeat(24)}`);
  await pan();
  const snapped = await scrollY(context);
  await sleep(200);
  check(snapped >= 360 && snapped % 360 === 0 && snapped === await scrollY(context),
        `pan must settle on a snap position: ${snapped}`);
  console.log(JSON.stringify({ linked, snapped }));
}
