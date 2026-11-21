// Owned capture data and Playwright automation, never shipped with the app.
import assert from 'node:assert/strict';
import {readFile, writeFile, unlink, mkdir} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {createHash} from 'node:crypto';
import {createServer} from 'node:http';
import {seedSidebarMatrix, verifyStatus} from './sidebar-status.mjs';

const SCREEN_TIMEOUT_MS = 60000;

function deadline(task, timeoutMs, onTimeout) {
  let timer;
  return Promise.race([
    task,
    new Promise((_, reject) => {
      timer = setTimeout(() => reject(onTimeout()), timeoutMs);
    }),
  ]).finally(() => clearTimeout(timer));
}

// The timer also covers Playwright operations without built-in timeouts, such
// as page evaluation and context teardown. A timed-out job owns no next page.
export async function captureEach(screens, capture, failed, timeoutMs = SCREEN_TIMEOUT_MS) {
  for (const screen of screens) {
    const controller = new AbortController();
    try {
      await deadline(capture(screen, controller.signal), timeoutMs, () => {
        const error = new Error(`Couldn't capture within ${timeoutMs / 1000}s. Try again.`);
        error.name = 'ScreenTimeout';
        controller.abort(error);
        return error;
      });
    } catch (error) {
      await failed(screen, error);
    }
  }
}

const [modulePath, executablePath, origin, state, output, selected] = process.argv.slice(2);
if (modulePath) await main();

async function main() {
  const screens = JSON.parse(selected);
  const failures = [];
  let holdReview = false;
  let activityReview = false;
  let releaseBarWorker;
  let failRetryTurn = true;
  let retryFailureGate = Promise.resolve();
  const captureActivity = screens.some(screen => screen.activity || screen.name.startsWith('d02-chat-tools'));
  const captureScript = screens.every(screen => screen.codemodeScript);
  const scriptPrompt = 'Review these totals.';
  const scriptAnswer = 'The script calculated 54.';
  const modelId = 'ridge-14b';
  const modelName = 'Ridge 14B';
  const providerName = 'Northstar AI';
  const projectTitle = 'Research lab';
  const projectSlug = 'research-lab';
  const projectFolder = `${state}/home/code/${projectSlug}`;
  const displayProjectFolder = `/home/morgan/code/${projectSlug}`;
  const sampleFile = 'sample_windows.py';
  const sampleLines = [
    '"""Group observations into complete review windows."""',
    '',
    'def complete_windows(samples, size=4):',
    '    if size < 1:',
    '        raise ValueError("Window size must be positive")',
    '',
    '    for start in range(0, len(samples) - size + 1, size):',
    '        window = samples[start : start + size]',
    '        yield sum(window) / len(window)',
    '',
    'averages = list(complete_windows([6, 7, 8, 9, 4, 5, 6, 7]))',
    'print(averages)',
  ];
  const answerText = 'The review is finished.';
  let closing, browser;
  const newSession = () => ({
    step: 'open browser context', pageErrors: [], consoleErrors: [], responses: [],
  });
  const setup = newSession();
  const closeContext = session => {
    if (!session.context) return;
    return session.closed ??= session.context.close();
  };
  const model = createServer(async (req, res) => {
    try {
      if (req.url === '/page') {
        res.writeHead(200, {'Content-Type': 'text/html'});
        return res.end(await readFile(new URL('./capture-page.html', import.meta.url)));
      }
      assert.equal(req.headers.authorization, 'Bearer capture-only');
      if (req.method === 'GET' && req.url === '/models') {
        res.writeHead(200, {'Content-Type': 'application/json'});
        return res.end(JSON.stringify({data: [{id: modelId, name: modelName,
          limit: {context: 100000, output: 1000}, modalities: {input: ['text'], output: ['text']}, reasoning: false}]}));
      }
      assert.equal(req.url, '/chat/completions');
      let raw = '';
      for await (const chunk of req) { raw += chunk; assert(raw.length < 4 * 1024 * 1024); }
      const body = JSON.parse(raw);
      assert.equal(body.model, modelId);
      const prompt = JSON.stringify(body.messages.findLast(m => m.role === 'user')?.content ?? '');
      const mention = prompt.includes('to check it.') || prompt.includes('Explain this part of');
      if (mention) {
        assert(prompt.includes('[`research/pipeline.py`#L12-20]') && prompt.includes('**`@Reviewer`**'),
          'the latest sent draft must contain both expanded mentions: ' + prompt.slice(-800));
      }
      if (body.stream && failRetryTurn && body.messages.some(m =>
        m.role === 'user' && JSON.stringify(m.content).includes('Test a failed turn.'))) {
        await retryFailureGate;
        res.writeHead(400, {'Content-Type': 'application/json'});
        return res.end(JSON.stringify({error: {message: 'Capture provider refusal'}}));
      }
      const child = body.messages.some(m => m.role === 'user' && JSON.stringify(m.content).includes('Read the project notes'));
      const waiting = body.stream && body.messages.some(m => m.role === 'user' && JSON.stringify(m.content).includes('Wait for the review.'));
      const hasResult = body.messages.some(m => m.role === 'tool');
      const notice = body.stream && body.messages
        .filter(m => m.role === 'user')
        .map(m => JSON.stringify(m.content).match(/Capture run notice: (failed|retry|limit)/))
        .find(Boolean);
      if (notice) {
        const [, kind] = notice;
        const [status, code] = kind === 'failed' ? [400, 'bad_request'] :
          kind === 'retry' ? [429, 'rate_limit_exceeded'] : [429, 'insufficient_quota'];
        res.writeHead(status, {'Content-Type': 'application/json', 'Retry-After': kind === 'retry' ? '12' : '180'});
        return res.end(JSON.stringify({error: {code, type: code, message: 'Capture only'}}));
      }
      if (waiting && (holdReview || (activityReview && hasResult))) {
        res.writeHead(200, {'Content-Type': 'text/event-stream'});
        res.write(': waiting\n\n');
        return;
      }
      const barTask = body.messages.find(m => m.role === 'user' && typeof m.content !== 'undefined'
        && JSON.stringify(m.content).includes('Capture worker:'));
      if (body.stream && barTask && !JSON.stringify(barTask.content).includes('Capture worker: summarize')) {
        res.writeHead(200, {'Content-Type': 'text/event-stream'});
        res.write(': worker still running\n\n');
        const release = () => {
          const chunks = [
            {delta: {content: 'The comparison is ready.'}, finish_reason: null},
            {delta: {}, finish_reason: 'stop'},
          ];
          for (const chunk of chunks) res.write(`data: ${JSON.stringify({choices: [{index: 0, ...chunk}]})}\n\n`);
          res.end('data: [DONE]\n\n');
        };
        releaseBarWorker = release;
        res.on('close', () => { if (releaseBarWorker === release) releaseBarWorker = undefined; });
        return;
      }
      const barParent = body.messages.find(m => m.role === 'user' && JSON.stringify(m.content).includes('Set up the subagent bar.'));
      let delta, finish = 'stop';
      const questionPrompt = body.messages.find(m => m.role === 'user' && JSON.stringify(m.content).includes('Ask how to record the results.'));
      if (body.stream && questionPrompt && !hasResult && body.tools?.some(t => t.function.name === 'ask_user')) {
        finish = 'tool_calls';
        const questions = [
          {question: 'Two windows are just under the minimum. What should happen to them?', options: [
            {label: 'Mark them provisional'}, {label: 'Drop them'}, {label: 'Keep them as final'}]},
          {question: 'Where should the rule be noted?', options: [
            {label: 'research/NOTES.md'}, {label: 'README.md'}]},
        ];
        if (JSON.stringify(questionPrompt.content).includes('sample')) questions.splice(0, 2,
          {question: 'Which sample should the regression check use?', options: [{label: 'The 2025 holdout'}, {label: 'A fresh 2026 split'}]});
        delta = {tool_calls: [{index: 0, id: 'capture-question', type: 'function', function: {
          name: 'ask_user', arguments: JSON.stringify({questions}),
        }}]};
      } else if (waiting && activityReview && body.tools?.some(t => t.function.name === 'file_read')) {
        finish = 'tool_calls';
        delta = {tool_calls: [{index: 0, id: 'capture-live-read', type: 'function', function: {
          name: 'file_read', arguments: JSON.stringify({path: 'notes.txt'}),
        }}]};
      } else if (body.stream && captureScript) {
        assert(body.messages.some(m => m.role === 'user' && JSON.stringify(m.content).includes(scriptPrompt)),
          'the script scenario must send its arithmetic prompt');
        const result = body.messages.find(m => m.role === 'tool' && m.tool_call_id === 'total-the-results');
        if (result) {
          const output = JSON.stringify(result.content);
          assert.match(output, /\b54\b/, `the runtime returned the script total: ${output.slice(0, 400)}`);
          delta = {content: scriptAnswer};
        } else {
          assert(!hasResult, 'do not confuse other tool results with the script result');
          assert(body.tools?.some(t => t.function.name === 'exec'), 'script review needs exec');
          finish = 'tool_calls';
          delta = {tool_calls: [{index: 0, id: 'total-the-results', type: 'function', function: {
            name: 'exec', arguments: JSON.stringify({code: '[12, 18, 24].reduce((total, count) => total + count, 0)'}),
          }}]};
        }
      } else if (mention) {
        delta = {content: 'I got both mentions.'};
      } else if (body.stream && prompt.includes('Confirm queued citations.')) {
        delta = {content: 'Queued citations checked.'};
      } else if (body.stream && prompt.includes('Summarize the queued comparison.')) {
        delta = {content: 'Queued comparison summarized.'};
      } else if (body.stream && barTask) {
        delta = {content: 'The summary is ready.'};
      } else if (body.stream && barParent) {
        const mixed = JSON.stringify(barParent.content).includes('Three workers.');
        const queue = JSON.stringify(barParent.content).includes('Keep the main run active.');
        const assignments = mixed ? ['summarize the notes', 'compare the sources', 'check the evidence'] : ['compare the sources'];
        if (!hasResult) {
          finish = 'tool_calls';
          delta = {tool_calls: assignments.map((assignment, index) => ({
            index, id: `capture-bar-${index}`, type: 'function', function: {
              name: 'subagent_start', arguments: JSON.stringify({
                agent_id: mixed ? ['capture-worker', 'capture-worker-2', 'capture-worker-3'][index] : 'capture-worker',
                task: `Capture worker: ${assignment}.`, background: !queue,
              }),
            },
          }))};
        } else {
          delta = {content: 'The workers are reviewing the notes.'};
        }
      } else if (!child && !hasResult && body.tools?.some(t => t.function.name === 'subagent_start')) {
        finish = 'tool_calls';
        delta = {tool_calls: [{index: 0, id: 'capture-delegate', type: 'function', function: {
          name: 'subagent_start', arguments: JSON.stringify({agent_id: 'research-reviewer', task: 'Read the project notes and give a short summary.'}),
        }}]};
        if (captureActivity && body.tools.some(t => t.function.name === 'file_read')) {
          for (const [index, name] of ['notes.txt', 'missing.txt'].entries()) {
            delta.tool_calls.push({index: index + 1, id: `capture-read-${index}`, type: 'function',
              function: {name: 'file_read', arguments: JSON.stringify({path: name})}});
          }
        }
      } else delta = {content: child ? 'The project notes are ready.' : 'The review is finished.'};
      // Connection validation also makes a non-streaming request.
      if (!body.stream) {
        res.writeHead(200, {'Content-Type': 'application/json'});
        return res.end(JSON.stringify({id: 'capture-check', object: 'chat.completion', model: modelId,
          choices: [{index: 0, message: {role: 'assistant', content: 'Ready'}, finish_reason: 'stop'}]}));
      }
      res.writeHead(200, {'Content-Type': 'text/event-stream'});
      res.end(`data: ${JSON.stringify({choices: [{index: 0, delta, finish_reason: null}]})}\n\ndata: ${JSON.stringify({choices: [{index: 0, delta: {}, finish_reason: finish}]})}\n\ndata: [DONE]\n\n`);
    } catch (error) {
      console.error('Capture provider:', error.stack ?? String(error));
      res.writeHead(500); res.end(String(error));
    }
  });
  await new Promise(resolve => model.listen(0, '127.0.0.1', resolve));
  const local = `http://127.0.0.1:${model.address().port}`;
  assert(![8192, 9333].includes(model.address().port));
  const {chromium} = createRequire(import.meta.url)(modulePath);
  const server = await chromium.launchServer({executablePath, headless: true, timeout: 30000,
    handleSIGTERM: false, handleSIGINT: false, handleSIGHUP: false});
  const pidFile = `${state}/capture-browser.pid`;
  await writeFile(pidFile, String(server.process().pid));
  async function closeBrowser() {
    await (closing ??= server.close());
    await unlink(pidFile).catch(error => { if (error.code !== 'ENOENT') throw error; });
  }
  for (const signal of ['SIGTERM', 'SIGINT']) process.once(signal, () => {
    void closeBrowser().finally(() => process.exit(1));
  });
  let headers, cookies, config, account, project, bot, pool, chat, emptyChat;
  function pageActions(session, screen, page, context, signal) {
    const role = (kind, name) => page.getByRole(kind, {name, exact: true});
    const button = name => role('button', name);
    const heading = (name, level = 1) => page.getByRole('heading', {name, level, exact: true});
    async function act(description, action) {
      signal?.throwIfAborted();
      session.step = description;
      return await action();
    }
    async function reportSend() {
      try {
        const dom = await page.evaluate(() => {
          const visible = element => !element.closest('[hidden], [inert]') && element.getClientRects().length;
          const all = selector => [...document.querySelectorAll(selector)].filter(visible);
          const control = element => ({
            text: element.innerText.trim().slice(0, 180),
            label: element.getAttribute('aria-label'),
            title: element.title || undefined,
            disabled: element.matches(':disabled, [aria-disabled="true"]'),
          });
          return {
            editors: [...document.querySelectorAll('textarea[aria-label="Message Kanto Bot"]')].map(field => ({
              value: field.value.slice(0, 1000), readonly: field.readOnly,
              busy: field.closest('[aria-busy]')?.getAttribute('aria-busy'),
              inert: field.closest('[inert]')?.getAttribute('inert'),
              hidden: !!field.closest('[hidden]'), focused: field === document.activeElement,
            })),
            send: all('button.composer-send, button.mobile-send-btn').map(control),
            project: all('.composer-checkout button, button[aria-label="Choose project"], .composer-access-trigger, button[aria-label="Choose access scope"]').map(control),
            attachments: all('.composer-attachment-strip:not(.message-attachment-strip)').map(control),
            notices: all('.kanto-toast, [role="alert"]').map(control),
          };
        });
        console.error('Capture send:', screen.name, JSON.stringify({dom, responses: session.responses}));
      } catch {
        console.error("Couldn't read the composer diagnostics. Try again.");
      }
    }
    const click = locator => act(`click ${locator}`, async () => {
      try {
        await locator.click();
      } catch (error) {
        if (error.name === 'TimeoutError' && locator.toString() === button('Send message').toString()) await reportSend();
        throw error;
      }
    });
    const ready = locator => act(`ready ${locator}`, () => locator.waitFor({state: 'visible'}));
    async function dismissQuestion() {
      await click(page.getByRole('group', {name: / asks$/}).getByRole('button', {name: 'Dismiss', exact: true}));
      await ready(page.getByText('Dismissed', {exact: true}).and(page.locator('.request-row-lead')));
      await ready(role('textbox', 'Message Kanto Bot'));
    }
    const goto = async path => {
      // SSR starts with System; the saved device preference proves client startup
      // finished before a click can be lost against server-only markup.
      await context.clearCookies({name: 'kanto.theme'});
      await act(`open ${path}`, () => page.goto(`${origin}${path}`, {waitUntil: 'domcontentloaded'}));
      if (headers) await act('ready saved appearance', () => page.locator(
        `#kanto-appearance-policy[data-theme-preference="${screen.light ? 'light' : 'dark'}"]`
      ).waitFor({state: 'attached'}));
    };
    async function ok(path, data = {}, bound = true) {
      return await act(`API ${path}`, async () => {
        const reply = await context.request.post(`${origin}${path}`, {headers: bound ? headers : {origin}, data, timeout: 15000});
        assert.equal(reply.status(), 200, `${path}: ${await reply.text()}`);
        return await reply.json();
      });
    }
    async function app() {
      await goto('/');
      await ready(button(screen.layout === 'phone' ? 'Open navigation' : 'Settings'));
    }
    async function openChat(id, phone) {
      await app();
      if (phone) await click(button('Open navigation'));
      await click(role('tab', 'Chats'));
      // Membership attributes disambiguate identical titles without a text assertion.
      await click(role('region', 'Chats').locator(`.chat-link[data-chat-id="${id}"]`));
      await ready(role('textbox', 'Message Kanto Bot').and(
        page.locator('[aria-busy="false"] textarea:not([readonly], [inert] *)')));
    }
    async function surface(tool, phone) {
      await click(button(phone ? 'Open tools' : 'Open workspace sidebar'));
      await ready(heading('Open a surface', 2));
      if (tool) await click(role('group', 'Open a surface').getByRole('button', {name: phone ? tool : `${tool} ${tool[0]}`, exact: true}));
    }
    async function browserPane(phone, visit = true) {
      await app();
      await surface('Browser', phone);
      const address = role('textbox', 'Search or enter address');
      await ready(address);
      if (!visit) return;
      await act(`fill ${address}`, () => address.fill(`${local}/page`));
      await act(`Enter ${address}`, () => address.press('Enter'));
      await ready(page.getByLabel('Browser page', {exact: true}));
      await act('ready Browser page: local page picture', () => page.waitForFunction(url => {
        const address = document.querySelector('input[aria-label="Search or enter address"], input[aria-label="Address"]');
        const surface = document.querySelector('[aria-label="Browser page"]');
        const picture = surface?.querySelector('canvas:not(.kanto-browser-video-waiting), img');
        return address?.value === url && surface?.getAttribute('aria-busy') === 'false'
          && picture && (picture.tagName !== 'IMG' || picture.naturalWidth > 0);
      }, `${local}/page`));
    }
    return {page, context, act, role, button, heading, click, ready, dismissQuestion, goto, ok, app, openChat, surface, browserPane, reportSend};
  }
  async function newPage(session, screen = {}, signal) {
    const context = await browser.newContext({viewport: screen.width ? {width: screen.width, height: 900}
      : screen.resized ? {width: screen.view === 'new-divider' ? 1024 : 1200, height: 900}
      : screen.layout === 'phone' ? {width: 390, height: 844} : {width: 1440, height: screen.short ? 560 : 900},
      deviceScaleFactor: 1, isMobile: screen.layout === 'phone', hasTouch: screen.layout === 'phone',
      colorScheme: screen.light ? 'light' : 'dark', serviceWorkers: 'block',
      ...(cookies ? {storageState: {cookies, origins: []}} : {})});
    session.context = context;
    if (signal?.aborted) {
      await closeContext(session);
      signal.throwIfAborted();
    }
    context.setDefaultTimeout(15000);
    context.setDefaultNavigationTimeout(30000);
    await context.route('**/*', route => [origin, local].includes(new URL(route.request().url()).origin)
      ? route.continue() : route.abort());
    const page = await context.newPage();
    page.on('pageerror', error => session.pageErrors.push(error.stack || error.message || String(error)));
    // Rust's panic hook can print the underlying reason before WASM throws
    // a generic "unreachable". Save it with the exception, not as a failure by itself.
    page.on('console', message => {
      if (message.type() !== 'error') return;
      session.consoleErrors.push(message.text());
      if (session.consoleErrors.length > 12) session.consoleErrors.shift();
    });
    page.on('response', response => {
      const path = new URL(response.url()).pathname;
      session.responses.push([response.request().method(), path, response.status()]);
      if (session.responses.length > 20) session.responses.shift();
      if (path === '/api/projects/terminal/read' && !session.terminalFailure) {
        void response.json().then(reply => {
          const status = reply?.Ok?.status;
          if (status?.phase === 'failed' && !session.terminalFailure) {
            session.terminalFailure = status.detail || 'Failed';
            console.error('Capture terminal:', screen.name, session.terminalFailure);
          }
        }, () => {});
      }
      if (response.status() >= 400 && response.url().startsWith(origin + '/api/')) {
        console.error('Capture HTTP:', screen.name ?? 'setup', response.status(), response.url());
        if (path === '/api/projects/git/query' && !session.gitError) {
          session.gitError = true;
          void response.text().then(body => console.error('Capture git query:', screen.name ?? 'setup', body.slice(0, 400)), () => {});
        }
      }
    });
    // These are real saved browser preferences, isolated per screenshot context.
    await page.addInitScript(({light, background, action, codemodeScript}) => {
      localStorage.setItem('kanto.appearance', JSON.stringify({theme: light ? 'light' : 'dark'}));
      if (codemodeScript) {
        localStorage.setItem('kanto.device-experience.json', JSON.stringify({
          chat: {codemode_calls: 'script', tool_calls: 'full'},
        }));
      }
      if (background === 'plain') localStorage.setItem('kanto.chat-background', 'null');
      if (action === 'shortcut-save' || action === 'leader-save-refused') {
        const setItem = Storage.prototype.setItem;
        Storage.prototype.setItem = function (key, value) {
          if (key === 'kanto.shortcuts') throw new DOMException('Storage denied', 'QuotaExceededError');
          return setItem.call(this, key, value);
        };
      }
    }, {light: screen.light, background: screen.background, action: screen.action, codemodeScript: screen.codemodeScript});
    return pageActions(session, screen, page, context, signal);
  }
  try {
    browser = await chromium.connect(server.wsEndpoint(), {timeout: 15000});
    const {page, context, goto, ok, button, ready, act, openChat} = await newPage(setup);
    await goto('/');
    const token = (await readFile(`${state}/data/initialization-token`, 'utf8')).trim();
    await ok('/api/provider/setup/complete', {request: {initialization_token: token,
      username: 'morgan', password: 'disposable capture password'}}, false);
    const {binding} = await ok('/api/auth/status', {}, false);
    headers = {origin, 'x-kanto-runtime': binding.runtime_id,
      'x-kanto-principal': binding.principal_id, 'x-kanto-session': binding.session_id};
    account = await ok('/api/provider/accounts/connect', {request: {operation_id: 'capture-connect', expected_revision: null,
      id: '', provider_id: 'custom', label: providerName, credential: JSON.stringify({api_key: 'capture-only',
        models_url: `${local}/models`, inference_url: `${local}/chat/completions`, protocol: 'openai_compatible'})}});
    assert(account.credential_present && account.enabled, 'local provider validation');
    const catalog = await ok('/api/provider/models', {provider_id: 'custom', account_id: account.id});
    assert(catalog.models.some(model => model.id === modelId), 'local model was discovered');
    config = await ok('/api/app/configuration/load');
    const main = config.agents.find(agent => agent.is_main_agent);
    assert.equal(main.id, 'coding', 'fresh fixture uses the stable built-in lead identity');
    Object.assign(main, {provider: 'custom', model: modelId, prompt: 'Delegate the review to a subagent.'});
    config.agents.push({...main, id: 'research-reviewer', name: 'Reviewer', is_main_agent: false,
      is_subagent: true, prompt: 'Give a short review of the project notes.'});
    if (screens.some(screen => screen.view === 'subagent-bar' || screen.mixed)) {
      config.agents.push({...config.agents.at(-1), id: 'capture-worker'});
      for (const [number, name] of [[2, 'Researcher'], [3, 'Verifier']]) {
        config.agents.push({...config.agents.at(-1), id: `capture-worker-${number}`, name});
      }
    }
    config.preferences.subagents_enabled = true;
    config.preferences.codemode = screens.some(screen => screen.codemodeScript) ? 'only' : 'off';
    config.default_runtime = {
      agent_id: main.id, provider_id: 'custom', model_id: modelId, thinking_variant: 'Default',
      model_selection: {kind: 'direct', provider_id: 'custom', account_id: account.id,
        model_id: modelId, protocol: 'OpenAiCompatible'},
    };
    await ok('/api/app/configuration/save', {configuration: config});
    await mkdir(projectFolder, {recursive: true});
    await writeFile(`${projectFolder}/notes.txt`, 'Review the new chat screen.\n');
    if (screens.some(screen => screen.view === 'editor' && screen.layout === 'phone')) {
      await writeFile(`${projectFolder}/${sampleFile}`, sampleLines.join('\n') + '\n');
    }
    if (screens.some(screen => screen.section === 'skills')) {
      for (const [folder, name, description] of [
        [`${state}/home/.agents/skills`, 'summarize', 'Summarize the key findings from notes.'],
        [`${projectFolder}/.agents/skills`, 'review-checklist', 'Check a change before review.'],
      ]) {
        await mkdir(`${folder}/${name}`, {recursive: true});
        await writeFile(`${folder}/${name}/SKILL.md`, `---\nname: ${name}\ndescription: ${description}\n---\nRead the notes and list the findings.\n`);
      }
    }
    if (screens.some(screen => ['mention', 'paste'].includes(screen.view))) {
      for (const path of ['research/pipeline.py', 'src/research/pipeline.py', 'tests/test_pipeline.py', 'data/samples/river.csv']) {
        await mkdir(`${projectFolder}/${path.slice(0, path.lastIndexOf('/'))}`, {recursive: true});
        await writeFile(`${projectFolder}/${path}`, '');
      }
    }
    if (screens.some(screen => screen.globalSkill)) {
      const source = `${state}/capture-skills`;
      await mkdir(`${source}/review-notes`, {recursive: true});
      await writeFile(`${source}/review-notes/SKILL.md`,
        '---\nname: review-notes\ndescription: Review project notes.\n---\nSummarize the notes.\n');
      await ok('/api/settings/skills/install', {request: {
        source, name: 'review-notes', scope: 'personal', project_directory_id: null,
      }});
    }
    chat = await ok('/api/app/chat/create', {title: 'Review the chat screen'});
    if (screens.some(screen => screen.reopen)) {
      emptyChat = await ok('/api/app/chat/create', {title: 'New conversation'});
    }
    project = await ok('/api/projects/open', {target: {Create: {title: projectTitle, path: projectFolder}}, chat_id: chat});
    if (screens.some(screen => screen.section === 'tools')) {
      const current = await ok('/api/settings/permissions/load');
      if (current.tools.includes('file_write')) {
        const rule = {tool: 'file_write', enabled: true, granted: true, rule: 'block',
          projects: null, paths: null, programs: null, hosts: null};
        const policy = {...current.policy, rules: [...current.policy.rules.filter(row => row.tool !== rule.tool), rule]};
        const saved = await ok('/api/settings/permissions/save', {request: {expected_revision: current.revision, policy}});
        assert.deepEqual(saved.policy.rules.find(row => row.tool === rule.tool), rule);
        assert.equal(saved.policy.internet, current.policy.internet);
      }
    }
    if (screens.some(screen => screen.section === 'extensions')) {
      await ok('/api/settings/extensions/install', {request: {expected_revision: null, bundle: {
        kind: 'instructions', id: 'review-notes', name: 'Review notes', version: '1',
        text: 'Summarize the change and list the checks you ran.',
      }}});
    }
    if (screens.some(screen => screen.section === 'hooks')) {
      const id = await ok('/api/hooks/identity');
      const saved = await ok('/api/hooks/save', {request: {
        id, expected_revision: 0, mutation_id: 'review-checklist',
        draft: {schema_version: 1, name: 'Check for review notes', event: 'before_success',
          scope: {kind: 'project', directory_id: project.selection.directory.id},
          filter: {tool_kinds: [], file_globs: [], outcomes: []},
          action: {kind: 'check', check: {kind: 'file_exists', directory_id: project.selection.directory.id, path: 'notes.txt'}},
          timeout_seconds: 10, failure_policy: 'warn', order: 0},
      }});
      assert.equal(saved.id, id);
      assert.equal(saved.revision, 1);
      assert.equal(saved.enabled, false);
    }
    bot = await ok('/api/bots/create', {draft: {name: 'Helper', avatar_seed: 'capture-helper', agent_id: main.id, provider: 'custom', model: modelId}});
    pool = await ok('/api/provider/pools/save', {request: {pool_id: null, expected_revision: 0, draft: {
      slug: 'local', label: 'Local models', description: '', paused: false,
      members: [{provider_id: 'custom', account_id: account.id, enabled: true, priority: 0, weight: 1}],
      aliases: [{id: null, slug: 'review', label: 'Review', declared_identity: modelId,
        requirements: {operation: 'conversation', input_tokens: 0, output_tokens: 0, input_modalities: ['text'],
          output_modalities: ['text'], tools: true, forced_tool_choice: false, reasoning: null},
        targets: [{id: null, provider_id: 'custom', account_id: account.id, model_id: modelId,
          protocol: 'OpenAiCompatible', enabled: true, priority: 0, weight: 1}]}],
      strategy: 'ordered', max_alternates: 0, queue_deadline_seconds: 60,
      limits: {concurrent_operations: 1, physical_attempts: null, reserved_tokens: null},
    }}});
    // Keep a successful empty run page from before the first send for the empty recipe.
    let emptyRunPage;
    if (screens.some(screen => screen.emptyTimeline)) {
      const from = Math.floor(Date.now() / 86400000) * 86400;
      emptyRunPage = await ok('/api/runs/list', {request: {from, to: from + 86400, before: null, limit: 50}});
      assert.deepEqual(emptyRunPage, {runs: [], next_before: null});
    }
    // Real admission, tool dispatch and durable completion; never invented rows.
    await goto('/');
    await ready(button('Settings'));
    if (!screens.every(screen => screen.emptyTimeline || screen.codemodeScript)) {
      const started = await ok('/api/v2/agent/run/start', {request: {
        chat_id: chat, prompt: 'Review the chat screen with a subagent.', access_scope: 'read_only',
        agent_id: main.id, preferred_provider_id: 'custom', preferred_model_id: modelId,
      }});
      assert(started.run_id, JSON.stringify(started));
      await openChat(chat, false);
      await ready(page.getByText(answerText, {exact: true}));
      await act('ready completed review', () => button('Stop generating').waitFor({state: 'hidden', timeout: 30000}));
      const tree = await ok('/api/agent/workers', {chat_id: chat});
      assert(tree.workers.length >= 2 && tree.workers.every(worker => worker.status === 'completed'), `finished lead and subagent runs: ${JSON.stringify(tree)}`);
      console.log('PASS: local provider validation; saved project, bot, model pool; completed lead and subagent runs.');
    }
    cookies = (await context.storageState()).cookies;
    await closeContext(setup);
    const sessions = new Map();
    await captureEach(screens, async (screen, signal) => {
      const session = newSession();
      sessions.set(screen, session);
      const start = performance.now();
      const png = `${output}/${screen.layout}/${screen.name}.png`;
      const {page, context, act, role, button, heading, click, ready, dismissQuestion, goto, ok,
        app, openChat, surface, browserPane, reportSend } = await newPage(session, screen, signal);
      const screenshot = () => act('write PNG', async () => {
        const bytes = await page.screenshot({animations: 'disabled', timeout: 15000});
        signal.throwIfAborted();
        await writeFile(png, bytes, {signal});
      });
      let barChat, resetBrowserProfiles;
      try {
        // These read-only views use friendly fixture paths. The server still
        // opens the real disposable project and stores blobs in its own data dir.
        const projectPreview = screen.view === 'project-picker' || screen.section === 'projects';
        const dataPreview = screen.section === 'data';
        const present = async (path, format) => page.route(origin + path, async route => {
          try {
            const response = await route.fetch();
            if (!response.ok()) return route.fulfill({response});
            const json = await response.json();
            format(json.Ok ?? json);
            await route.fulfill({status: response.status(), json});
          } catch (error) {
            console.error(`Capture fixture: ${screen.name} ${path}: ${error.message.split('\n')[0]}`);
            await route.abort();
          }
        });
        const refreshProjectPreview = async () => {
          // First render uses a server snapshot. Refresh through the project
          // dialog so the owned browser consumes the display-only aliases.
          await click(button('Choose project'));
          await click(button('Open folder…'));
          const dialog = role('dialog', 'Open directory');
          const reads = ['/api/workspaces/list', '/api/app/projects']
            .map(path => page.waitForResponse(response => response.url() === origin + path && response.ok()));
          await click(dialog.getByRole('button', {name: 'Refresh', exact: true}));
          await act('read the refreshed project paths', () => Promise.all(reads));
          await ready(dialog.and(page.locator('[aria-busy="false"]')));
          await click(dialog.getByRole('button', {name: 'Cancel', exact: true}));
        };
        if (projectPreview) {
          const shorten = field => rows => {
            const selected = rows.find(row => row[field] === projectFolder);
            assert(selected, 'the authorized projects response contains the disposable workspace');
            selected[field] = displayProjectFolder;
          };
          await present('/api/app/projects', shorten('location'));
          await present('/api/workspaces/list', shorten('path'));
        }
        if (dataPreview) await present('/api/infrastructure/settings', settings => {
          if (settings.storage_path === `${state}/data/blobs`) settings.storage_path = '~/.local/share/kanto/blobs';
        });
        if (screen.reset) {
          const now = Math.floor(Date.now() / 1000);
          await page.route('**/api/attention/list', route => route.fulfill({json: {count: 2, rows: [
            {event_id: 'quota:local', kind: {kind: 'quota_low', account_id: 'Local account', window: 'Weekly', used_percent: 100, resets_at: null}},
            {event_id: 'reset:local', kind: {kind: 'reset_expiring', account_id: 'Local account', benefit_id: 'saved', expires_at: now + 86400}},
          ].map(row => ({...row, bot_id: null, project_id: null, chat_id: null, since: 0, seen: false}))}}));
          await page.route('**/api/provider/usage/accounts', route => route.fulfill({json: [{
            account_id: 'Local account', provider_id: 'custom', label: providerName, enabled: true,
            plan: null, cached_usage: null, unpriced_credit_quantity: null,
            reset_support: {status: 'supported', protocol: 'test'}, latest_reset: null,
            quota: {provider_id: 'custom', account_id: 'Local account', verified_subject: null, revision: 1,
              observed_at: now, fresh_until: now + 3600, source: 'test', ordinary_usage_allowed: false, available_reset_count: 1,
              windows: [{window: {id: 'weekly', label: 'Weekly', kind: 'requests', period: {kind: 'weekly'}},
                unit: 'requests', semantics: 'test', model_ids: [], operation: null}],
              benefits: [{id: 'saved', expires_at: now + 86400, affected_windows: ['weekly'], available: true}]},
          }]}));
        }
        if (screen.emptyTimeline) {
          await page.route('**/api/runs/list', route => route.fulfill({json: emptyRunPage}));
        }
        const phone = screen.layout === 'phone';
        if (screen.view === 'settings' || screen.view === 'detail' || screen.view === 'add-provider') {
          const projectDetail = screen.section === 'projects' && screen.view === 'detail';
          const id = screen.section === 'providers' ? account.id : screen.section === 'models' ? pool.id
            : screen.section === 'bots' ? bot.id : screen.section === 'agents' ? main.id
            : null;
          if (projectPreview) {
            await app();
            await refreshProjectPreview();
            await click(button('Settings'));
            await click(page.locator('#settings-destination-projects'));
          } else {
            await goto(`/settings/${screen.section}${screen.view === 'detail' ? `/${id}` : ''}`);
          }
          const displayPath = page.getByText(displayProjectFolder, {exact: true});
          const projectRow = page.locator('.sk-row-main').filter({has: displayPath});
          if (projectDetail) {
            await click(projectRow);
            const folder = page.locator('.sk-row').filter({
              has: page.getByText('Folder', {exact: true}),
            });
            await ready(folder.getByText(displayProjectFolder, {exact: true}));
          } else {
            await ready(heading(screen.view === 'detail' && screen.section === 'providers' ? 'Custom Provider' : screen.title));
          }
          if (screen.section === 'providers' && screen.view !== 'detail') {
            await ready(page.getByText(providerName, {exact: true}));
          }
          if (screen.section === 'projects' && screen.view === 'settings') await ready(projectRow);
          if (screen.section === 'bots' && screen.view === 'settings') await ready(button(/Helper/));
          if (screen.section === 'models' && screen.view === 'settings') await ready(button(/Local models/));
          if (screen.globalSkill && phone) {
            const installed = role('region', 'Skills').locator('.kanto-setting-row')
              .filter({has: page.getByText('review-notes', {exact: true})});
            await ready(installed.getByText('Personal', {exact: true}));
          } else if (screen.globalSkill) {
            await ready(page.getByText('review-notes', {exact: true}).first());
            await ready(page.getByText('Personal', {exact: true}).first());
          }
          if (screen.section === 'chat') {
            const enabled = page.locator(':enabled');
            await ready(role('switch', 'Paste files as attachments').and(enabled));
            await ready(role('switch', 'Composer at the bottom').and(enabled));
          }
          if (screen.section === 'memory') await ready(role('switch', 'Enable memory'));
          if (screen.section === 'usage') await ready(role('heading', 'Breakdown'));
          if (screen.section === 'tools') await ready(role('heading', 'Tool rules'));
          if (screen.section === 'editor-terminal') await ready(role('heading', 'Editor'));
          if (screen.section === 'secrets') await ready(page.getByText('No secrets', {exact: true}));
          if (screen.section === 'network') await ready(button('Add proxy'));
          if (screen.section === 'data') {
            await ready(page.getByText('Usage history', {exact: true}));
            await ready(page.getByText('~/.local/share/kanto/blobs', {exact: true}));
          }
          if (screen.action === 'background') {
            const tiles = role('radiogroup', 'Chat background');
            await act('scroll to Chat background', () => tiles.scrollIntoViewIfNeeded());
            const picture = screen.picture ?? 'Plum garden';
            await click(tiles.getByRole('radio', {name: picture, exact: true}));
            await act(`wait for saved ${picture}`, () => tiles.getByRole('radio', {name: picture, checked: true}).waitFor());
            if (phone) await ready(role('img', 'Chat background preview').and(
              page.locator('img, canvas[data-painted="true"]')));
            else await act('wait for the selected picture to paint', () => page.waitForFunction(() => {
              const thumb = document.querySelector('.sk-backdrop-tile[aria-checked="true"] .sk-backdrop-thumb');
              const canvas = document.querySelector('.sk-backdrop-preview canvas[data-painted-src]');
              return thumb && canvas && getComputedStyle(thumb).backgroundImage.includes(canvas.dataset.paintedSrc);
            }));
            await act('center background and preview', () => tiles.locator('..').evaluate(el =>
              el.scrollIntoView({block: 'center'})));
          }
          if (screen.action === 'provider-refresh') {
            await click(page.getByRole('button').filter({
              has: page.getByText(providerName, {exact: true}),
            }));
            await page.route('**/api/provider/accounts/refresh', route => route.fulfill({status: 403, json: 'Not allowed'}));
            await click(button('Refresh account'));
            await ready(page.getByText("Couldn't refresh the models. Try again.", {exact: true}));
          }
          if (screen.action === 'provider-save') {
            await act('edit name', () => role('textbox', 'Name').fill('Renamed provider'));
            await page.route('**/api/provider/accounts/update', route => route.fulfill({status: 403, json: 'Not allowed'}));
            await click(button('Save'));
            await ready(page.getByText("Couldn't save the provider. Try again.", {exact: true}));
          }
          if (screen.action === 'agent-save') {
            if (phone) await click(page.getByRole('button', {name: /Sisyphus/}));
            const save = button('Save');
            const name = role('textbox', 'Name');
            await ready(name);
            await act('edit name', () => name.fill('Renamed agent'));
            const route = '**/api/app/configuration/save';
            await page.route(route, route => route.fulfill({status: 403, json: 'Not allowed'}));
            await click(save);
            const failure = page.getByText("Couldn't save the agent. Try again.", {exact: true});
            await ready(failure);
            await act('show save controls', () => failure.scrollIntoViewIfNeeded());
            await screenshot();
            await page.unroute(route);
            await act('save successfully', () => Promise.all([
              page.waitForResponse(response => response.url().endsWith('/api/app/configuration/save') && response.ok()),
              save.click(),
            ]));
            await act('clear save feedback', () => failure.waitFor({state: 'hidden'}));
            await act('confirm saved name', async () => assert((await ok('/api/app/configuration/load')).agents.some(agent => agent.name === 'Renamed agent')));
            await ok('/api/app/configuration/save', {configuration: {...config, revision: (await ok('/api/app/configuration/load')).revision}});
          }
          if (screen.action === 'add-to-chat') {
            await act('show the Add to chat binding', () => page.locator('[id="shortcut-app.composer.addSelection"]').evaluate(row => row.scrollIntoView({block: 'center'})));
          }
          if (screen.action === 'shortcut-save') {
            await click(button('Add keybinding'));
            const editor = role('dialog', 'Add keybinding');
            await act('record shortcut', () => editor.getByRole('button', {name: 'Record shortcut'}).press('Control+Alt+J'));
            await click(editor.getByRole('button', {name: 'Add', exact: true}));
            await ready(editor.getByText("Couldn't save shortcuts. Try again.", {exact: true}));
          }
          if (screen.action === 'open-import') {
            await click(button('Import…'));
            await ready(role('dialog', 'Import'));
          }
          if (screen.action === 'import' || screen.action === 'too-large') {
            let backup;
            if (screen.action === 'import') {
              const exported = await ok('/api/data-maintenance/backup/export', {request: {scope: 'agent_profiles'}});
              const agent = exported.data.agent_profiles[0];
              exported.data.agent_profiles = [{
                id: 'imported-copy-editor', name: 'Copy editor', description: agent.description,
                instructions: agent.instructions, provider: agent.provider, model: agent.model,
                thinking_variant: agent.thinking_variant,
              }];
              exported.sha256 = createHash('sha256').update(JSON.stringify([
                exported.format_version, exported.exported_at, exported.data, exported.exclusions,
              ])).digest('hex');
              backup = Buffer.from(JSON.stringify(exported));
            } else {
              backup = Buffer.alloc(8 * 1024 * 1024 + 1, ' ');
            }
            await click(button('Import…'));
            const dialog = role('dialog', 'Import');
            await act('choose backup', () => dialog.locator('input[type=file]').setInputFiles(
              {name: 'kanto-export.json', mimeType: 'application/json', buffer: backup}));
            if (screen.action === 'too-large') {
              await ready(dialog.getByRole('alert').getByText('That file is over 8 MiB.'));
            } else {
              await click(dialog.getByRole('button', {name: 'Preview', exact: true}));
              await click(dialog.getByRole('button', {name: 'Import', exact: true}));
              await ready(page.getByText(/^Imported \d+ agents?$/));
            }
          }
          if (screen.view === 'add-provider') {
            await click(button('Add provider'));
            await ready(role('dialog', 'Add provider'));
            if (screen.method) await click(role('dialog', 'Add provider').getByRole('button', {name: 'Claude', exact: true}));
          }
        } else if (screen.view === 'new-bot') {
          await app();
          await click(button('Open navigation'));
          await click(role('tab', 'Bots'));
          await click(button('Create bot'));
          const editor = role('dialog', 'New bot');
          await ready(editor.getByLabel('Name', {exact: true}));
          await ready(page.locator('#mobile-navigation-drawer.open'));
          await click(editor.getByRole('button', {name: 'Bot reasoning', exact: true}));
          const reasoning = role('dialog', 'Bot reasoning picker');
          await click(reasoning.getByRole('option', {name: 'Model default'}));
          await ready(editor.getByLabel('Instructions', {exact: true}));
        } else if (screen.view === 'question') {
          const questionChat = await ok('/api/app/chat/create', {title: 'Review the results'});
          await openChat(questionChat, phone);
          const first = 'Mark them provisional';
          const next = 'Where should the rule be noted?';
          const rowLead = name => page.getByText(name, {exact: true}).and(page.locator('.request-row-lead'));
          const band = page.getByRole('group', {name: / asks$/});
          const panel = step => band.getByRole('listbox', {name: step, exact: true});
          const pick = name => band.getByRole('option', {name, exact: false});
          const special = screen.question === 'header';
          await act('ask about the results', () => role('textbox', 'Message Kanto Bot').fill(
            special ? 'Ask how to record the results. Pick a sample.' : 'Ask how to record the results.'));
          await click(button('Send message'));
          await act('show the question in the composer', async () => {
            try { await band.waitFor({state: 'visible', timeout: 25000}); }
            catch (error) { throw new Error(`${error.message.split('\n')[0]} — ${(await page.locator('.chat-message-column').innerText()).replaceAll('\n', ' ').slice(-500)}`); }
          });
          await ready(pick(first).or(pick('The 2025 holdout')));
          await act('replace only the editor', () => role('textbox', 'Message Kanto Bot').waitFor({state: 'hidden'}));
          const field = band.getByRole('textbox', {name: 'Your answer', exact: true});
          const focusedField = field.and(page.locator('input:focus'));
          if (!phone && screen.question === 'other') {
            await act('open Other with 4', () => band.press('4'));
            await ready(focusedField);
            await field.fill('Discard this answer');
            await act('Escape returns from Other to the options', () => page.keyboard.press('Escape'));
            await ready(pick(first));
            await act('reopen Other with 4', () => band.press('4'));
            await act('verify the reopened answer is focused and empty', async () => {
              await focusedField.waitFor({state: 'visible'});
              assert.equal(await focusedField.inputValue(), '');
              assert.equal(await rowLead('Not answered, the run stopped').count(), 0);
            });
            await page.mouse.move(0, 0);
            await screenshot();

            // Escape closes Other first. From the options, there is no editor
            // to close, so the global Escape shortcut stops the active run.
            await act('Escape returns to the options again', () => focusedField.press('Escape'));
            await ready(pick(first));
            await act('Escape from the options stops the run', () => band.press('Escape'));
            await ready(rowLead('Not answered, the run stopped'));
            await ready(role('textbox', 'Message Kanto Bot'));
          } else if (['second', 'other', 'answered'].includes(screen.question)) {
            if (phone) await click(pick(first));
            else await act('pick the first answer with 1', () => band.press('1'));
            await ready(panel(next));
            if (screen.question !== 'second') {
              await click(band.getByRole('button', {name: 'Back', exact: true}));
              await ready(pick(first));
              await click(pick(first));
              await click(pick('Other…'));
              await ready(focusedField);
              if (screen.question === 'answered') {
                await field.fill('docs/results.md');
                await click(band.getByRole('button', {name: 'Send', exact: true}));
                await ready(rowLead('Answered'));
                assert(await band.isVisible(), 'answered hold keeps the question in the composer');
                await ready(role('textbox', 'Message Kanto Bot'));
                await ready(page.getByText('Mark them provisional · docs/results.md', {exact: true}).and(page.locator('.request-row-detail')));
              }
            }
          } else if (screen.question === 'dismissed') {
            await dismissQuestion();
          } else if (screen.question === 'stopped') {
            await click(button('Stop generating'));
            await ready(rowLead('Not answered, the run stopped'));
            await ready(role('textbox', 'Message Kanto Bot'));
          } else if (screen.question === 'compact') {
            await act('shorten the phone viewport while the question is open', () =>
              page.setViewportSize({width: 390, height: 320}));
          } else if (special) {
            await ready(band.locator('.request-head').getByText(main.name, {exact: true}));
            await ready(pick('The 2025 holdout'));
          }
        } else if (screen.view === 'chat') {
          await openChat(chat, phone);
          if (!screen.codemodeScript) await ready(role('region', 'Conversation')
            .locator('[data-answer-text]').getByText(answerText, {exact: true}));
          if (screen.spawnedAgent) {
            const fold = page.locator('.activity-line[title="Show steps"]');
            if (await fold.count()) await click(fold.first());
            await ready(page.locator('.agent-face[title="Reviewer"]').first());
          }
          if (screen.notice) {
            const noticeChat = await ok('/api/app/chat/create', {title: 'Review the project notes'});
            await openChat(noticeChat, phone);
            await act('enter the run notice prompt', () => role('textbox', 'Message Kanto Bot').fill(`Capture run notice: ${screen.notice}`));
            await click(button('Send message'));
            if (screen.notice === 'failed') {
              const failure = role('region', 'Conversation').getByRole('alert')
                .filter({hasText: /^Couldn't finish\.$/});
              await ready(failure);
              await button('Stop generating').waitFor({state: 'detached'});
              assert.equal(await failure.count(), 1, 'one failure alert for this turn');
            } else if (screen.notice === 'retry') {
              await ready(role('region', 'Conversation').getByText(/retrying in \d+s/i));
            } else {
              await ready(page.getByText(/^Usage limit reached · /));
              await click(button('Resume at reset'));
              await ready(button('Resume at reset').and(page.locator('[aria-pressed="true"]')));
              const alternate = button('Use another account');
              await click(alternate);
              await ready(page.getByText('No other account', {exact: true}));
              const choices = phone ? page.locator('.limit-choices')
                : role('group', 'Use another account').and(page.locator(':popover-open'));
              const menuLink = choices.getByRole('button', {name: 'Pools & models', exact: true});
              await act('verify the account menu is painted, not clipped', async () => {
                await ready(menuLink);
                const inView = await menuLink.evaluate(element => {
                  const rect = element.getBoundingClientRect();
                  return element.contains(document.elementFromPoint(
                    rect.left + rect.width / 2, rect.top + rect.height / 2));
                });
                assert(inView, 'the expanded account menu must not be clipped or covered');
              });
            }
          } else if (screen.activity === 'open') {
            await click(page.locator('.activity-line[title="Show steps"]'));
            const steps = page.locator('.activity-step');
            const rows = [
              steps.locator('.work-card .tool-head'),
              steps.locator('button[title^="Read notes.txt · "]'),
              steps.locator('button[title^="Read missing.txt · "]'),
            ];
            for (const row of rows) await ready(row);
            await act('verify equal activity row spacing', async () => {
              const centers = await Promise.all(rows.map(row => row.evaluate(element => {
                const bounds = element.getBoundingClientRect();
                return bounds.top + bounds.height / 2;
              })));
              const gaps = [centers[1] - centers[0], centers[2] - centers[1]];
              console.log(`Activity row spacing: ${screen.name} ${gaps.join(', ')}px`);
              assert(gaps[0] > 0 && Math.abs(gaps[0] - gaps[1]) <= 1, 'activity rows have even spacing');
            });
          } else if (screen.activity === 'live') {
            const waitingChat = await ok('/api/app/chat/create', {title: 'Review the project notes'});
            await ok('/api/projects/open', {target: {Saved: project.selection.record.id}, chat_id: waitingChat});
            await openChat(waitingChat, phone);
            if (!phone) await ready(button('Choose project').filter({hasText: projectTitle}));
            activityReview = true;
            await act('start another review', () => role('textbox', 'Message Kanto Bot').fill('Wait for the review.'));
            await click(button('Send message'));
            const fold = page.locator('.activity-line').filter({has: page.locator('.activity-label[aria-live="polite"]')});
            const openFold = fold.and(page.locator('[aria-expanded="true"]'));
            const closedFold = fold.and(page.locator('[aria-expanded="false"]'));
            const note = page.locator('.activity-step').getByText('notes.txt', {exact: false}).first();
            await ready(fold.and(page.locator('button')));
            await ready(fold.locator('.activity-time'));
            const initialTime = await fold.locator('.activity-time').textContent();
            await act('advance the live clock', () => fold.locator('.activity-time').filter({hasNotText: initialTime}).waitFor());
            if (await closedFold.isVisible()) await click(closedFold);
            await ready(note);
            await click(openFold);
            await ready(closedFold);
            await act('hide the live step', () => note.waitFor({state: 'hidden'}));
            await click(closedFold);
            await ready(note);
          } else if (screen.codemodeScript) {
            await role('textbox', 'Message Kanto Bot').fill(scriptPrompt);
            await click(button('Send message'));
            const conversation = role('region', 'Conversation');
            await ready(conversation.locator('[data-answer-text]').getByText(scriptAnswer, {exact: true}));
            await button('Stop generating').waitFor({state: 'detached'});
            const script = conversation.locator('.codemode-call');
            const activity = conversation.locator('.activity-line[title="Show steps"]');
            const foldedTools = conversation.getByRole('button', {name: /\. Show tool calls$/});
            const scriptOrFold = script.or(activity).or(foldedTools).first();
            try {
              await ready(scriptOrFold);
            } catch (error) {
              const {entries} = await ok('/api/conversations/transcript', {request: {
                chat_id: chat, before: null, through: Number.MAX_SAFE_INTEGER, limit: 20,
              }});
              console.error('Capture script:', screen.name, JSON.stringify({
                rows: entries.map(({message}) => [message.role, message.tool_name, message.tool_success]),
                controls: await conversation.getByRole('button').allTextContents(),
              }));
              throw error;
            }
            if (!await script.isVisible() && await activity.isVisible()) await click(activity);
            if (!await script.isVisible() && await foldedTools.isVisible()) await click(foldedTools);
            const scriptToggle = script.getByRole('button').and(page.getByTitle('Script', {exact: true}));
            await ready(scriptToggle);
            if (await scriptToggle.getAttribute('aria-expanded') === 'false') await click(scriptToggle);
            await ready(script.getByLabel('Script', {exact: true}));
            await ready(script.getByText('54', {exact: true}));
          }
        } else if (screen.view === 'terminal' || screen.view === 'editor') {
          await openChat(chat, phone);
          if (screen.view === 'terminal') {
            await surface('Terminal', phone);
            const terminal = role('region', 'Project host terminal');
            await ready(terminal);
            await click(terminal.getByRole('button', {name: 'Start', exact: true}));
            const confirmation = role('dialog', 'Start the terminal');
            await click(confirmation.getByRole('button', {name: 'Start terminal', exact: true}));
            await ready(terminal.locator('.kanto-terminal-row').first());
          } else {
            await surface('Editor', phone);
            if (phone) {
              const projectFiles = page.locator('.kanto-ide-tree[aria-label="Project files"]');
              await click(role('tablist', 'Open files').getByRole('button', {name: 'Explorer', exact: true}));
              await click(projectFiles.getByRole('button', {name: sampleFile, exact: true}));
              await click(role('tablist', 'Open files').getByRole('button', {name: 'Explorer', exact: true}));
            } else {
              await click(button('Go to file'));
              const file = role('combobox', 'Go to file');
              await file.fill('notes.txt');
              await file.press('Enter');
            }
            const source = page.locator('.kanto-editor-source-line');
            await ready(source.filter({hasText: phone ? 'def complete_windows(' : 'Review the new chat screen.'}));
            if (phone) await ready(source.filter({hasText: 'yield sum(window) / len(window)'}));
          }
        } else if (screen.view === 'bot') {
          await app();
          await click(button('Open navigation'));
          await click(role('tab', 'Bots'));
          const botRow = button('Open Helper');
          if (screen.menu) {
            await act('open bot options', () => botRow.click({button: 'right'}));
            await ready(page.getByRole('heading', {name: 'Helper', exact: true}).last());
          } else {
            await click(botRow);
            await click(role('region', 'Helper chats').getByRole('button', {name: 'New chat with Helper', exact: true})
              .and(page.locator('.phone-bot-action')));
            await role('tab', 'Bots').waitFor({state: 'hidden'});
            await ready(role('textbox', 'Message Kanto Bot'));
          }
        } else if (screen.view === 'new-divider') {
          const unread = await ok('/api/app/chat/create', {title: 'Review the latest results'});
          // Produce real messages without displaying (and acknowledging) them.
          const started = await ok('/api/v2/agent/run/start', {request: {
            chat_id: unread, prompt: 'Review the latest results.', access_scope: 'read_only',
            agent_id: main.id, preferred_provider_id: 'custom', preferred_model_id: modelId,
          }});
          await act('wait for the off-screen review to settle', async () => {
            const deadline = performance.now() + 15000;
            while (performance.now() < deadline) {
              const {workers} = await ok('/api/agent/workers', {chat_id: unread});
              const root = workers.find(worker => worker.run_id === started.run_id);
              if (root?.status === 'completed') return;
              assert(!root || ['queued', 'running', 'waiting'].includes(root.status),
                'the off-screen review has to finish successfully');
              await new Promise(resolve => setTimeout(resolve, 100));
            }
            throw Error("Couldn't finish the off-screen review. Try again.");
          });
          const summary = (await ok('/api/app/chats')).find(row => row.id === unread);
          assert(summary?.last_message_id > 0, 'the completed review has a stored transcript');
          const {entries} = await ok('/api/conversations/transcript', {
            request: {chat_id: unread, before: null, through: summary.last_message_id, limit: 20},
          });
          const first = entries.find(e => e.message.role === 'user').message.id;
          const last = entries.at(-1).message.id;
          assert(last > first);
          const path = '/api/chats/' + unread + '/seen';
          const mark = await context.request.put(origin + path, {headers, data: {through: first}});
          assert(mark.ok(), await mark.text());
          const boundary = (await ok('/api/app/chats')).find(row => row.id === unread);
          assert.equal(boundary.seen_through, first, 'only the first stored message has been seen');
          if (screen.reopen) await openChat(emptyChat, phone);
          const marked = page.waitForResponse(response => response.url() === origin + path
            && response.request().method() === 'PUT' && response.ok()).then(() => true, () => false);
          await openChat(unread, phone);
          const divider = role('separator', 'New messages');
          await ready(divider);
          await act('reveal the new divider', () => page.waitForFunction(() => {
            const divider = document.querySelector('.new-divider');
            const port = divider?.closest('.chat-scroll-area');
            const box = divider?.getBoundingClientRect(), frame = port?.getBoundingClientRect();
            return !!(box && frame && box.top >= frame.top && box.bottom <= frame.bottom);
          }));
          assert.equal(await marked, true, 'the chat was marked seen after opening');
          const chats = await ok('/api/app/chats');
          assert.equal(chats.find(row => row.id === unread).seen_through, last);
        } else if (screen.view === 'selection') {
          await openChat(chat, phone);
          const composer = role('textbox', 'Message Kanto Bot');
          const phase = screen.phase;
          const select = async (first, last = first) => first.evaluate((start, end) => {
            const selection = getSelection();
            const range = document.createRange();
            range.setStart(start, 0);
            range.setEnd(end ?? start, (end ?? start).childNodes.length);
            selection.removeAllRanges();
            selection.addRange(range);
          }, last === first ? null : await last.elementHandle());
          if (phase.startsWith('quote')) {
            const transcript = role('region', 'Conversation');
            const answer = transcript.locator('[data-answer-text] .transcript-markdown p').filter({hasText: /^The review is finished\.$/}).last();
            await ready(answer);
            if (!phone) {
              await composer.press('Control+Shift+E');
              const toast = page.locator('.kanto-toast').getByText('Select some text first.', {exact: true});
              await ready(toast);
              await toast.waitFor({state: 'hidden'});
              await transcript.focus();
            }
            await answer.scrollIntoViewIfNeeded();
            await act('select an answer', () => select(answer));
            const quote = page.locator(phone ? '.selection-quote-phone' : '.selection-quote');
            await ready(quote);
            if (phase !== 'quote') {
              await page.evaluate(() => document.fonts.ready.then(() => {}));
              if (phone) await quote.tap();
              else await page.keyboard.press('Control+Shift+E');
              const peek = role('dialog', `"${answerText}"`);
              const note = peek.getByLabel('Note for this chip', {exact: true});
              await ready(note);
              await ready(peek.locator('.chip-peek-body').getByText(answerText, {exact: true}));
              const chips = page.locator('.chat-message-editor-owner:not([hidden], [inert]) .composer-chip:visible');
              await ready(chips.filter({has: button(`"${answerText}"`)}));
              if (phone) {
                assert.equal(await chips.count(), 1, 'the active phone composer has one quote chip');
              }
              await note.fill('Is this still true?');
              if (phase === 'quote-draft') await button('Done').tap();
            }
          } else {
            if (phase.startsWith('terminal') || phase === 'sent') {
              await surface('Terminal', false);
              const terminal = page.locator('.kanto-terminal');
              await click(terminal.getByRole('button', {name: 'Start', exact: true}));
              await click(terminal.getByRole('button', {name: 'Start terminal', exact: true}));
              const input = terminal.locator('.kanto-terminal-input');
              const rows = terminal.locator('.kanto-terminal-row');
              const command = "printf 'Research\\nNotes\\nSummary\\n'";
              await act('type the three-line command', async () => {
                try {
                  const enabled = input.and(page.locator(':enabled'));
                  const failed = terminal.getByRole('status').filter({hasText: /^Failed$/});
                  await enabled.or(failed).first().waitFor({state: 'visible'});
                  assert(await enabled.isVisible(),
                    "Couldn't start the supervised capture terminal. Try again."
                    + (session.terminalFailure ? ` (${session.terminalFailure})` : ''));
                } catch (error) {
                  const statuses = await terminal.getByRole('status').allTextContents();
                  console.error('Terminal status:', JSON.stringify(statuses));
                  throw error;
                }
                await input.focus();
                await page.keyboard.insertText(command);
              });
              await ready(rows.filter({hasText: command}));
              await act('run the three-line command', () => input.press('Enter'));
              const first = rows.filter({hasText: /^Research\s*$/});
              const last = rows.filter({hasText: /^Summary\s*$/});
              try { await ready(last); }
              catch (error) {
                console.error('Terminal rows:', JSON.stringify((await rows.allTextContents()).map(row => row.trimEnd()).filter(Boolean)));
                throw error;
              }
              await terminal.locator('.kanto-terminal-grid').focus();
              await act('select terminal output', async () => await select(first, last));
              const pill = terminal.locator('.selection-terminal');
              await ready(pill);
              if (phase !== 'terminal') {
                await click(pill);
                await ready(page.locator('.composer-chip').filter({hasText: 'Terminal · 3 lines'}));
              }
            }
            if (phase.startsWith('editor') || phase === 'sent') {
              if (phase === 'sent') {
                await click(page.getByRole('button', {name: 'Close tab', exact: true}).last());
              }
              await surface('Editor', false);
              await click(button('Go to file'));
              const quick = role('combobox', 'Go to file');
              await act('open notes.txt', async () => { await quick.fill('notes.txt'); await quick.press('Enter'); });
              const receiver = page.locator('.kanto-editor-input-receiver');
              await ready(receiver);
              await receiver.press('Control+A');
              const pill = page.locator('.editor-selection-action');
              await ready(pill);
              if (phase === 'editor-chip') {
                await page.locator('.kanto-editor-source-line').first().click({button: 'right'});
                await click(page.locator('.editor-selection-menu'));
                await ready(page.locator('.composer-chip').filter({hasText: 'notes.txt · L1'}));
              } else if (phase === 'sent') {
                await receiver.press('Control+Shift+E');
                await ready(page.locator('.composer-chip').filter({hasText: 'notes.txt · L1'}));
                await composer.press('End');
                await composer.pressSequentially('Why is this check here?');
                await click(button('Send message'));
                const bubble = page.locator('.sent-bubble').last();
                await ready(bubble.getByText('Why is this check here?', {exact: true}));
                await ready(bubble.getByText('Terminal', {exact: true}));
                await ready(bubble.getByText('notes.txt · L1', {exact: true}));
              }
            }
          }
        } else if (screen.view === 'sent-chips') {
          // Use the seeded project's chat so admission has the same workspace as
          // the other mention recipes.
          await openChat(chat, phone);
          const editor = role('textbox', 'Message Kanto Bot');
          await act('enter a quoted passage and follow-up', () => editor.fill(
            `> **Quote** — Is this still true?\n> ${answerText}\n\nExplain this part of [\`research/pipeline.py\`#L12-20] with **\`@Reviewer\`**.`));
          await click(button('Send message'));
          const bubble = page.locator('[data-message-role=user] .sent-bubble').last();
          await ready(bubble.locator('.sent-context-quote')
            .getByText(answerText, {exact: true}));
          await ready(bubble.locator('.sent-mark').filter({hasText: 'research/pipeline.py'}));
          await ready(bubble.locator('.sent-mark').filter({hasText: 'Reviewer'}));
          await ready(page.getByText('I got both mentions.', {exact: true}));
          await act('finish the reply', () => button('Stop generating').waitFor({state: 'hidden', timeout: 30000}));
        } else if (['mention', 'paste'].includes(screen.view)) {
          // Use a fresh draft for each scroll position so Undo doesn't reuse
          // the chip identities from another capture.
          const draftChat = screen.scroll ? await ok('/api/app/chat/create', {title: 'Check the research pipeline'}) : chat;
          if (screen.scroll) {
            await ok('/api/projects/open', {target: {Registered: project.selection.directory.id}, chat_id: draftChat});
          }
          await openChat(draftChat, false);
          const editor = role('textbox', 'Message Kanto Bot');
          await editor.fill('');
          const list = role('listbox', 'Mention a file or agent');
          const file = list.getByRole('option').filter({has: page.locator('.mention-name').filter({hasText: /^pipeline\.py$/})}).filter({has: page.locator('.mention-dir').filter({hasText: /^research$/})});
          if (screen.scroll) {
            await editor.fill('Review the chat screen with a subagent.');
            await click(button('Send message'));
            await ready(page.getByText('The review is finished.', {exact: true}));
            await button('Stop generating').waitFor({state: 'detached', timeout: 30000});
          }
          const draft = screen.short ? [
            'Review the research pipeline.',
            'Have another agent check the data assumptions and one verify the regression tests.',
            'Keep the changes small.',
            '',
          ].join('\n').repeat(4) : '';
          const tail = '\nCheck the sample sizes.\nKeep the notes beside the code.\nRun the regression tests.\nCompare the results.\nKeep the changes small.';
          const mention = ['files', 'shortcuts'].includes(screen.phase) ? '@pipe' : '@pipe#12-20';
          await act('type a mention', async () => {
            await editor.fill(`${draft}Look at `);
            await editor.press('End');
            await editor.pressSequentially(mention);
          });
          await ready(file);
          if (screen.phase === 'shortcuts') {
            await editor.press('ArrowDown');
            await ready(list.getByRole('option', {selected: true}));
            await editor.press('Escape');
            await list.waitFor({state: 'hidden'});
            await editor.press('Backspace');
            await editor.press('e');
            await ready(file);
          }
          if (screen.phase === 'short') {
            await click(file);
            const caret = (await editor.inputValue()).length;
            await page.keyboard.insertText(tail);
            await editor.evaluate((field, at) => field.setSelectionRange(at, at), caret);
            await act('show another file mention', () => editor.pressSequentially('and check @pipe#12-20'));
            await ready(file);
          }
          if (['agent', 'chips'].includes(screen.phase) || screen.view === 'paste') {
            await click(file);
            await ready(page.locator('.composer-chip').filter({hasText: 'research/pipeline.py'}));
            if (screen.phase === 'chips') {
              await act('remove the whole file chip with Backspace', () => editor.press('Backspace'));
              await act('confirm chip removal', () => page.waitForFunction(() =>
                document.activeElement.value === 'Look at ' && !document.querySelector('.composer-chip')));
              await act('restore the file chip with Undo', () => editor.press('Control+z'));
              await ready(page.locator('.composer-chip').filter({hasText: 'research/pipeline.py'}));
              await editor.press('End');
            }
            await act('type an agent mention', () => editor.pressSequentially('and ask @Re'));
            const agent = list.getByRole('option', {name: 'Reviewer Subagent', exact: true});
            await ready(agent);
            if (screen.phase === 'chips' || screen.view === 'paste') {
              await click(agent);
              await act('continue after the agent chip', () => editor.pressSequentially('to check it.'));
              await ready(page.locator('.composer-chip').filter({hasText: 'Reviewer'}));
            }
          }
          if (screen.view === 'paste') {
            const paste = async text => {
              await page.evaluate(text => navigator.clipboard.writeText(text), text);
              await editor.press('Control+v');
            };
            await context.grantPermissions(['clipboard-read', 'clipboard-write']);
            await act('paste a short line', () => paste(' Short text.'));
            assert((await editor.inputValue()).endsWith('to check it. Short text.'));
            await editor.press('Control+z');
            const output = Array.from({length: 42}, (_, i) =>
              `tests/test_pipeline.py::test_window_${i} PASSED [ ${Math.floor(i * 100 / 42)}%]`).join('\n');
            const pill = button('Pasted · 42 lines');
            const peek = role('dialog', 'Pasted · 42 lines');
            await act('paste 42 lines', () => paste(output));
            await ready(pill);
            if (screen.phase === 'peek') {
              if (screen.short) await page.keyboard.insertText(tail);
              await click(pill);
              await ready(peek);
            } else if (screen.phase === 'backspace') {
              await editor.press('Backspace');
              await act('remove the whole paste chip', () => pill.waitFor({state: 'detached'}));
              assert((await editor.inputValue()).endsWith('to check it. '));
            } else if (screen.phase === 'recall') {
              const replies = page.getByText('I got both mentions.', {exact: true});
              const nextReply = replies.nth(await replies.count());
              await click(button('Send message'));
              await ready(nextReply);
              await button('Stop generating').waitFor({state: 'detached', timeout: 30000});
              await editor.press('ArrowUp');
              await ready(pill);
              await editor.press('ArrowUp');
              assert.equal(await editor.inputValue(), 'Review the chat screen with a subagent.');
              await editor.press('ArrowDown');
              await ready(pill);
              await editor.press('ArrowDown');
              assert.equal(await editor.inputValue(), '');
              await editor.press('ArrowUp');
              await ready(pill);
            }
          }
          if (screen.scroll) {
            await act('scroll the chip draft', () => editor.evaluate((field, fraction) => {
              const max = field.scrollHeight - field.clientHeight;
              if (max <= 0) throw new Error('The draft should scroll.');
              const style = getComputedStyle(field);
              const line = parseFloat(style.lineHeight);
              const top = parseFloat(style.paddingTop);
              // Keep the middle capture near halfway, at the start of a line.
              field.scrollTop = fraction === 1 ? max : top + Math.round((max * fraction - top) / line) * line;
            }, screen.scroll));
            await act('move the chip layer with the draft', () => page.waitForFunction(() => {
              const field = document.querySelector('.chat-message-editor-owner:not([hidden]) textarea');
              const layer = field?.parentElement.querySelector('.composer-chip-layer');
              return field?.scrollTop > 0 && -parseFloat(layer?.style.getPropertyValue('--chip-scroll-offset')) === field.scrollTop;
            }));
          }
        } else if (screen.view === 'bot-page') {
          const older = await ok('/api/app/chat/create', {title: 'Previous sources'});
          const newest = await ok('/api/app/chat/create', {title: 'Weekly sources refresh'});
          const group = await ok('/api/app/chat/create', {title: 'Compare sources together'});
          const other = await ok('/api/bots/create', {draft: {
            name: 'Reader', avatar_seed: 'capture-reader', agent_id: main.id, provider: 'custom', model: modelId,
          }});
          for (const id of [older, newest, group]) await ok('/api/chats/bots/add', {chat_id: id, bot_id: bot.id});
          await ok('/api/chats/bots/add', {chat_id: group, bot_id: other.id});
          const paused = screen.step === 'paused' || screen.step === 'marked';
          if (paused) {
            await openChat(newest, true);
            await role('textbox', 'Message Kanto Bot').fill('Review the weekly sources.');
            await click(button('Send message'));
            const review = role('region', 'Conversation').locator('[data-answer-text]');
            await ready(review.getByText('The review is finished.', {exact: true}));
            await button('Stop generating').waitFor({state: 'detached'});
            await page.route('**/api/attention/list', route => route.fulfill({json: {count: 1, rows: [{
              event_id: 'bot-ask:capture-review', bot_id: bot.id, project_id: null, chat_id: newest,
              since: Math.floor(Date.now() / 1000), seen: false,
              kind: {kind: 'bot_ask', ask_id: 'capture-review', run_id: 'capture-review-run',
                bot_name: bot.name, scope: 'commands', action: 'Run a command', command: 'git status'},
            }]}}));
          }
          await app();
          await click(button('Open navigation'));
          await click(role('tab', 'Bots'));
          await ready(button('Open Helper'));
          if (screen.step !== 'bots') {
            await click(button('Open Helper'));
            const list = role('region', 'Helper chats');
            const row = id => list.locator(`[data-chat-id="${id}"]`);
            await ready(role('searchbox', 'Search bot chats'));
            await ready(row(newest));
            await ready(row(older));
            assert.equal(await row(group).count(), 0);
            if (screen.step === 'edit') {
              await click(button('Edit Helper'));
              await ready(role('dialog', 'Helper').getByLabel('Name', {exact: true}));
            }
            if (paused) {
              await ready(row(newest).getByText('Waiting for your OK', {exact: true}));
              await ready(row(newest).getByText('Weekly sources refresh', {exact: true}));
              await verifyStatus(row(newest), 'ask');
            }
            if (screen.step === 'marked') {
              await click(row(newest));
              await ready(page.locator('.pd-need-marked').getByText('git status', {exact: true}));
            }
          }
        } else if (screen.view === 'sidebar') {
          const matrix = screen.rowStatus
            ? await seedSidebarMatrix(page, ok, main, screen.title === 'Bots')
            : null;
          await app();
          if (phone) await click(button('Open navigation'));
          await click(role('tab', screen.title));
          if (matrix) {
            const sidebar = role('region', 'Chats');
            const chatRow = id => sidebar.locator(`[data-chat-id="${id}"]`).first();
            for (const row of matrix) {
              const item = screen.title === 'Bots'
                ? button(`Open ${row.bot.name}`)
                : chatRow(row.id).locator('..');
              await act(`show ${row.title} in the sidebar`, () => verifyStatus(item, row.glyph));
            }
            if (screen.title === 'Bots') {
              const waiting = page.locator('.sidebar-bot-open').filter({has: page.locator('.row-status-glyph')});
              await act('waiting bots are first', async () => {
                const shown = await waiting.evaluateAll(nodes => nodes.map(node => node
                  .querySelector('.row-status-glyph').dataset.state));
                assert.deepEqual(shown.slice(0, 2), ['ask', 'question']);
              });
            }
            if (screen.phoneStatus && screen.title === 'Chats') {
              await act('phone chat rows show their state without a timestamp', async () => {
                const row = chatRow(matrix.find(row => row.glyph === 'working').id).locator('..');
                assert.equal(await row.locator('time').count(), 0);
                await page.getByRole('tablist', {name: 'Chat tabs'}).waitFor({state: 'hidden'});
              });
            }
            if (screen.tabStatus) {
              for (const row of matrix) await click(chatRow(row.id));
              const tabs = role('tablist', 'Chat tabs');
              for (const row of matrix) {
                const tab = tabs.locator(`[role="tab"][title="${row.title}"]`);
                await act(`show ${row.title} in the tab strip`, () => verifyStatus(tab, row.glyph));
              }
            }
          } else {
            await ready(screen.title === 'Bots' ? button('Open Helper') : screen.title === 'Projects'
              ? button(projectTitle) : role('region', 'Chats').locator(`[data-chat-id="${chat}"]`).first());
          }
          if (screen.renameFailure) {
            const row = role('region', 'Chats').locator(`[data-chat-id="${chat}"]`).first();
            await page.route('**/api/conversations/edit', route => route.fulfill({status: 503, json: {}}));
            await act('open chat options', () => row.click({button: 'right'}));
            await click(role('dialog', 'Chat options').getByRole('button', {name: 'Rename', exact: true}));
            const editor = role('dialog', 'Rename chat');
            const name = editor.getByRole('textbox', {name: 'Chat name', exact: true});
            await act('change chat name', () => name.fill('Review the notes'));
            await act('finish fonts before renaming', () => page.evaluate(() => document.fonts.ready.then(() => {})));
            await click(editor.getByRole('button', {name: 'Save name', exact: true}));
            await ready(page.locator('.kanto-toast').filter({hasText: "Couldn't rename the chat. Try again."}));
          }
          if (screen.open) await click(button(projectTitle));
          if (screen.hover) await act('hover Helper', () => button('Open Helper').hover());
        } else if (screen.view === 'browser' || screen.view === 'tools' || screen.view === 'more') {
          await browserPane(phone, !phone || !!screen.recent);
          if (screen.recent) {
            await act('ready saved local visit', () => page.waitForFunction(
              url => localStorage.getItem('kanto.browser-recent')?.includes(url), `${local}/page`));
            // Open a blank browser tab from the currently owned page. Reopening
            // an outer workspace tab may briefly show blank then reattach the page.
            await click(button('More'));
            await click(role('dialog', 'More').getByRole('button', {name: 'Page keyboard', exact: true}));
            await click(role('tablist', 'Browser tabs').getByRole('button', {name: 'New browser tab', exact: true}));
            const recent = role('list', 'Recent pages');
            const savedVisit = recent.getByRole('button').filter({
              has: page.getByText(`${local}/page`, {exact: true}),
            });
            await ready(savedVisit);
            assert.equal(await savedVisit.count(), 1, 'one recent visit for the fixture URL');
          }
          if (screen.view === 'tools') {
            await click(button('Tools, 1 open'));
            await ready(role('dialog', 'Tools'));
          }
          if (screen.view === 'more') {
            await click(button('More'));
            await ready(role('dialog', 'More'));
          }
        } else if (screen.view === 'subagent-bar') {
          barChat = await ok('/api/app/chat/create', {title: 'Compare the sources'});
          await openChat(barChat, phone);
          const editor = role('textbox', 'Message Kanto Bot');
          await act('send worker assignments', () => editor.fill(
            'Set up the subagent bar.' + (screen.mixed ? ' Three workers.' : '')
            + (screen.queueMessage ? ' Keep the main run active.' : '')));
          await click(button('Send message'));
          const toggle = page.locator('.agent-switch-toggle');
          const menu = role('menu', 'Switch chat');
          const mainChat = button('Main chat');
          const worker = page.getByRole('menuitem', {name: /Reviewer/});
          await ready(toggle.filter({hasText: screen.mixed ? '3 subagents · 1 done' : 'Reviewer · Capture worker: compare the sources.'}));
          if (screen.queueMessage) {
            await act('queue a message while the main run is still working', async () => {
              await ready(button('Stop generating'));
              const queued = 'Check the citations after the comparison.';
              await editor.fill(queued);
              await editor.press('Enter');
              const queue = page.locator('[aria-label="Queued messages"]');
              await ready(queue.getByText(queued, {exact: true}));
              const [barBox, queueBox] = await Promise.all([toggle.boundingBox(), queue.boundingBox()]);
              assert(barBox && queueBox && barBox.y + barBox.height <= queueBox.y, 'bar is above the queued message');
            });
          }
          if (screen.switches) {
            await click(toggle);
            await ready(menu);
            await act('Escape returns to the toggle', async () => {
              await menu.getByRole('menuitem', {name: 'Main chat'}).press('Escape');
              await menu.waitFor({state: 'detached'});
              assert.equal(await toggle.evaluate(node => node === document.activeElement), true);
            });
            await act('arm from the composer and return from the worker', async () => {
              await editor.fill('Preserve this draft.');
              await editor.press('Control+x');
              await ready(page.locator('.agent-switch-keys.armed'));
              await editor.press('ArrowDown');
              await ready(toggle.filter({hasText: 'Talking to Reviewer'}));
              const readyEditor = editor.and(page.locator('[aria-busy="false"] textarea:not([readonly], [inert] *)'));
              await ready(readyEditor);
              await readyEditor.focus();
              await readyEditor.press('Control+x');
              await ready(page.locator('.agent-switch-keys.armed'));
              await editor.press('ArrowUp');
              await act('switch back to the main chat with ArrowUp', () =>
                toggle.filter({hasText: 'Reviewer · Capture worker:'}).waitFor({state: 'visible'}));
              await ready(readyEditor);
              assert.equal(await editor.inputValue(), 'Preserve this draft.');
              await editor.selectText();
              await editor.press('Control+x');
              assert.equal(await editor.inputValue(), '');
              assert.equal(await page.locator('.agent-switch-keys.armed').count(), 0);
              await editor.press('Control+x');
              await editor.press('1');
              await ready(mainChat);
              await click(mainChat);
              await act('switch back to the main chat with the Main chat button', () =>
                toggle.filter({hasText: 'Reviewer · Capture worker:'}).waitFor({state: 'visible'}));
              await ready(readyEditor);
            });
          }
          if (screen.tapSwitch) {
            await act('tap a worker and return to the main chat', async () => {
              await toggle.tap();
              await ready(worker);
              assert.equal(await menu.locator('kbd').count(), 0);
              assert((await worker.boundingBox()).height >= 44);
              await worker.tap();
              await ready(toggle.filter({hasText: 'Talking to Reviewer'}));
              await ready(editor);
              await mainChat.tap();
              await ready(toggle.filter({hasText: 'Reviewer · Capture worker:'}));
              await toggle.tap();
              await ready(menu);
              await page.locator('.agent-switch-phone .agent-switch-dismiss').tap({position: {x: 1, y: 150}});
              await menu.waitFor({state: 'detached'});
            });
          }
          if (screen.openSwitcher) {
            await click(toggle);
            await ready(worker);
          }
        } else if (screen.view === 'subagents') {
          const workerChat = screen.empty
            ? await ok('/api/app/chat/create', {title: 'New conversation'}) : chat;
          await openChat(workerChat, phone);
          await surface('Subagents', phone);
          const panel = role('region', 'Subagent activity');
          await ready(panel);
          if (screen.empty) {
            await ready(panel.getByText(/^(No subagents yet\.|No subagents in this conversation yet\.)$/));
          } else {
            const worker = panel.locator(phone ? '.phone-work-row' : '.kanto-subagent-row')
              .filter({hasText: 'Read the project notes'});
            // The workers list derives its name from recorded assignment data.
            await ready(worker.and(page.locator(phone ? '[data-state="done"]' : '[data-state="completed"]')));
          }
        } else if (screen.view === 'dashboard') {
          if (screen.agentQuestion) {
            const questionChat = await ok('/api/app/chat/create', {title: 'Review the results'});
            await openChat(questionChat, phone);
            await act('ask about the sample', () => role('textbox', 'Message Kanto Bot').fill('Ask how to record the results. Pick a sample.'));
            await click(button('Send message'));
            await ready(page.getByRole('group', {name: / asks$/}));
          } else if (screen.stopFailure) {
            const waitingChat = await ok('/api/app/chat/create', {title: 'Review the project notes'});
            await openChat(waitingChat, false);
            holdReview = true;
            await act('start the review', () => role('textbox', 'Message Kanto Bot').fill('Wait for the review.'));
            await click(button('Send message'));
            await ready(button('Stop generating'));
            await page.route('**/api/agent/run/cancel', route => route.fulfill({status: 503, json: {}}));
          } else {
            await app();
          }
          if (phone) await click(button('Open navigation'));
          if (screen.completedTimeline) await ready(role('textbox', 'Message Kanto Bot'));
          await click(button('Dashboard'));
          await ready(heading('Dashboard'));
          if (screen.reset) await ready(button('Use reset').first());
          if (screen.agentQuestion) await ready(page.locator(`.agent-face[title="${main.name}"]`).first());
          if (screen.emptyTimeline) await ready(page.getByText('Nothing has run yet.', {exact: true}));
          if (screen.completedTimeline || screen.stopFailure) await ready(heading('Today', 2));
          if (screen.completedTimeline) await ready(page.locator('.dash-done-row').filter({hasText: 'Review the chat screen'}).first());
          if (screen.stopFailure) {
            await act('finish fonts before stopping', () => page.evaluate(() => document.fonts.ready.then(() => {})));
            await click(page.locator('.dash-stop').first());
            await ready(page.locator('.kanto-toast').filter({hasText: "Couldn't stop the run. Try again."}));
          }
          if (screen.runSheet || screen.pinch) {
            const timeline = role('group', 'Timeline. Swipe to pan, pinch to zoom.');
            await ready(timeline);
            if (screen.runSheet) {
              await click(timeline.locator('button[aria-haspopup="dialog"]').first());
              await ready(page.locator('.pd-sheet-title'));
            } else {
              const box = await timeline.boundingBox();
              const cdp = await context.newCDPSession(page);
              const x = Math.round(box.x + box.width / 2), y = Math.round(box.y + box.height / 2);
              const send = (type, distance) => cdp.send('Input.dispatchTouchEvent', {type, touchPoints:
                distance ? [{x: x - distance, y, id: 1}, {x: x + distance, y, id: 2}] : []});
              await send('touchStart', 18);
              for (const distance of [30, 50, 80]) await send('touchMove', distance);
              await send('touchEnd', 0);
              await cdp.detach();
            }
          }
          if (screen.yesterday) { await click(button('Earlier day')); await ready(heading('Yesterday', 2)); }
        } else if (screen.view === 'retry-turn') {
          const failedChat = await ok('/api/app/chat/create', {title: 'A failed turn'});
          failRetryTurn = true;
          await openChat(failedChat, phone);
          await role('textbox', 'Message Kanto Bot').fill('Test a failed turn.');
          let releaseFailure;
          retryFailureGate = new Promise(resolve => { releaseFailure = resolve; });
          let streamedRun;
          try {
            const [subscription] = await Promise.all([
              page.waitForRequest(r => r.url().endsWith('/api/v3/agent/run/stream')),
              click(button('Send message')),
            ]);
            streamedRun = subscription.postDataJSON().run_id;
          } catch (error) {
            if (error.name === 'TimeoutError' && error.message.includes('waitForRequest')) await reportSend();
            throw error;
          } finally {
            // A failure completed before the view attaches will not have a live retry action.
            releaseFailure();
          }
          const card = role('region', 'Conversation').locator('.transcript-failed-turn');
          const retry = card.getByRole('button', {name: 'Try again', exact: true});
          const alert = card.getByRole('alert');
          await ready(retry);
          assert.equal(await alert.innerText(), "Couldn't finish.");
          const request = '**/api/v3/agent/run/retry';
          if (screen.phase === 'pending' || screen.phase === 'refused') {
            let release;
            const held = new Promise(resolve => { release = resolve; });
            await page.route(request, async route => {
              if (screen.phase === 'pending') await held;
              await route.fulfill({status: 403, json: 'Capture refusal'});
            });
            try {
              await click(retry);
              if (screen.phase === 'pending') {
                await ready(retry.and(page.locator(':disabled[aria-busy="true"]')));
                await screenshot();
              }
            } finally {
              release();
            }
            await ready(alert.filter({hasText: /^Couldn't retry\.$/}));
            await ready(retry.and(page.locator(':enabled[aria-busy="false"]')));
          } else if (screen.phase === 'accepted') {
            failRetryTurn = false;
            // Read the real response before Chromium can discard the request
            // body on a run attachment change. The UI receives the same reply.
            let outcome;
            await page.route(request, async route => {
              const response = await route.fetch({maxRedirects: 0});
              if (response.ok()) outcome = await response.json();
              await route.fulfill({response});
            }, {times: 1});
            await click(retry);
            await retry.waitFor({state: 'detached'});
            assert(outcome, 'retry returned a successful receipt');
            assert.equal(outcome.status, 'accepted');
            assert.equal(outcome.receipt.request.source_run_id, streamedRun);
            assert.notEqual(outcome.receipt.run.run_id, streamedRun);
            await ready(page.getByText('The review is finished.', {exact: true}));
          }
        } else if (screen.view === 'leader-key') {
          await goto('/settings/shortcuts');
          const row = page.locator('[id="shortcut-app.leader"]');
          const edit = row.getByRole('button', {name: 'Edit Leader key', exact: true});
          await ready(row);
          await act('show the Leader key', () => row.scrollIntoViewIfNeeded());
          if (screen.phase !== 'row') {
            if (!phone) await act('reveal the Leader edit control', () => row.hover());
            await click(edit);
            const editor = role('dialog', 'Leader key');
            await ready(editor);
            if (screen.phase !== 'edit') {
              await click(editor.getByRole('button', {name: 'Ctrl+Space', exact: true}));
              const recorder = editor.getByRole('button', {name: 'Record shortcut', exact: true});
              await ready(recorder);
              await recorder.press('Control+Alt+J');
              await click(editor.getByRole('button', {name: 'Save', exact: true}));
              if (screen.phase === 'refused') {
                await ready(editor.getByText("Couldn't save shortcuts. Try again.", {exact: true}));
              } else {
                await editor.waitFor({state: 'hidden'});
                await page.reload();
                await ready(row.getByText('Alt', {exact: true}));
                await row.scrollIntoViewIfNeeded();
                if (screen.phase === 'menu') {
                  await app();
                  const menu = page.locator(phone ? '.phone-leader-menu' : '.desktop-leader-menu');
                  await page.keyboard.press('Control+Space');
                  assert.equal(await menu.count(), 0);
                  await page.keyboard.press('Control+Alt+J');
                  await ready(menu.getByRole('heading', {name: 'General', exact: true}));
                  if (phone) {
                    assert.equal(Math.round((await menu.boundingBox()).width), page.viewportSize().width,
                      'the phone Leader sheet spans the viewport');
                  }
                }
              }
            }
          }
        } else if (screen.view === 'browser-profiles') {
          const phase = screen.phase;
          const rosterPath = '/api/browser/profiles';
          const changePath = rosterPath + '/change';
          const readRoster = async () => (await ok(rosterPath)).Ok;
          const changeProfiles = async (change, roster) => {
            const result = await ok(changePath, {request: {expected_revision: roster.revision, change}});
            assert(result.Ok, JSON.stringify(result));
            return result.Ok;
          };
          let roster = await readRoster();
          const initial = roster;
          let reading = roster.profiles.find(p => p.name === 'reading notes');
          if (!reading) {
            roster = await changeProfiles({action: 'create', name: 'reading notes'}, roster);
            reading = roster.profiles.find(p => p.name === 'reading notes');
          }
          resetBrowserProfiles = async () => {
            let latest = await readRoster();
            if (latest.agent_profile !== initial.agent_profile) {
              latest = await changeProfiles({action: 'set_agent', id: initial.agent_profile}, latest);
            }
            if (latest.default_profile !== initial.default_profile) {
              latest = await changeProfiles({action: 'set_default', id: initial.default_profile}, latest);
            }
            for (const profile of latest.profiles.filter(p => !initial.profiles.some(old => old.id === p.id))) {
              latest = await changeProfiles({action: 'delete', id: profile.id}, latest);
            }
          };
          await goto('/settings/browser');
          const profiles = role('region', phone ? 'Browsing' : 'Profiles');
          const agents = role('region', phone ? 'Browsing' : 'Agents');
          const profileButton = name => profiles.getByRole('button', {name, exact: true});
          const agentButton = agents.getByRole('button', {name: 'Agent profile', exact: true});
          const readingRow = () => profiles.locator('.sk-row-main').filter({
            has: page.getByText('Reading notes', {exact: true}),
          });
          await ready(readingRow());
          const route = '**' + changePath;
          let release;
          if (phase.endsWith('-refused') || phase.endsWith('-pending')) {
            const held = new Promise(resolve => { release = resolve; });
            await page.route(route, async request => {
              if (phase.endsWith('-pending')) await held;
              await request.fulfill({status: 403, json: 'Capture refusal'});
            });
          }
          const capturePending = async locator => {
            try {
              await ready(locator);
              await screenshot();
            } finally {
              release();
            }
          };
          if (phase.startsWith('add')) {
            await click(profileButton('Add profile'));
            const dialog = role('dialog', phone ? 'New profile' : 'Add profile');
            await dialog.getByRole('textbox', {name: 'Name', exact: true}).fill('writing notes');
            if (phase !== 'add-dialog') {
              const save = dialog.getByRole('button', {name: 'Save', exact: true});
              await click(save);
              if (phase === 'add-pending') {
                await capturePending(dialog.locator('button:disabled').filter({hasText: 'Save'}));
              }
              if (phase === 'add-refused' || phase === 'add-pending') {
                await ready(dialog.getByText("Couldn't add the profile. Try again.", {exact: true}));
              } else {
                await ready(profileButton('Writing notes'));
                assert((await readRoster()).profiles.some(p => p.name === 'writing notes'));
              }
            }
          } else if (phase.startsWith('default')) {
            await click(readingRow());
            const dialog = role('dialog', 'Reading notes');
            await ready(dialog.getByText('Default profile', {exact: true}));
            if (phase !== 'default-dialog') {
              await click(dialog.getByRole('button', {name: 'Make default', exact: true}));
              if (phase === 'default-pending') {
                await capturePending(dialog.locator('button:disabled').filter({hasText: 'Make default'}));
              }
              if (phase === 'default-refused' || phase === 'default-pending') {
                await ready(dialog.getByText("Couldn't change the default profile. Try again.", {exact: true}));
              } else {
                await ready(dialog.getByText('This is the default', {exact: true}));
                assert.equal((await readRoster()).default_profile, reading.id);
              }
            }
          } else if (phase.startsWith('agent')) {
            await click(agentButton);
            const choice = role('listbox', 'Agent profile').getByRole('option', {name: 'Reading notes', exact: true});
            await ready(choice);
            if (phase !== 'agent-picker') {
              await click(choice);
              if (phase === 'agent-pending') {
                await capturePending(agentButton.and(page.locator(':disabled')));
              }
              if (phase === 'agent-refused' || phase === 'agent-pending') {
                await ready(page.getByText("Couldn't change the agent profile. Try again.", {exact: true}));
              } else {
                await ready(agentButton.getByText('Reading notes', {exact: true}));
                assert.equal((await readRoster()).agent_profile, reading.id);
              }
            }
          }
        } else {
          await app();
          await ready(role('textbox', 'Message Kanto Bot'));
          if (screen.view === 'empty' && !phone && !screen.background) {
            await ready(page.locator('.kanto-wide-backdrop-art canvas[data-painted="true"]'));
          }
          if (screen.view === 'surface') { await surface(null, phone); await ready(heading('Open a surface', 2)); }
          if (screen.view === 'project-picker') {
            await refreshProjectPreview();
            await click(button('Choose project'));
            const choice = page.getByRole('menuitemradio').filter({
              has: page.getByText(projectTitle, {exact: true}),
            });
            await act('show the home-relative project choice', async () => {
              try {
                await ready(choice.getByText(`~/code/${projectSlug}`, {exact: true}).first());
              } catch (error) {
                const options = await page.getByRole('menuitemradio').allTextContents();
                throw new Error(`${error.message.split('\n')[0]} | options: ${JSON.stringify(options)}`);
              }
            });
          }
          if (screen.view === 'advanced-model-settings') {
            await openChat(chat, phone);
            await click(button('Choose agent, model and effort'));
            await click(button('Advanced model settings'));
            const dialog = role('dialog', 'Advanced model settings');
            await ready(dialog);
            const save = dialog.getByRole('button', {name: 'Save', exact: true});
            await ready(save.and(page.locator(':enabled')));
            const failure = dialog.getByRole('alert').getByText("Couldn't save the model settings. Try again.", {exact: true});
            if (screen.phase === 'refused') {
              await page.route('**/api/app/model-settings/save', route => route.fulfill({status: 403, json: 'Not allowed'}));
              await click(save);
              await ready(failure);
            } else {
              assert.equal(await dialog.getByRole('alert').count(), 0, 'the fresh form has no save error');
            }
          }
          if (screen.view === 'model-picker') {
            await click(button(phone ? 'Message composer' : 'Choose agent, model and effort'));
            await click(button('Choose model'));
            await ready(page.getByPlaceholder('Search models…', {exact: true}));
            await ready(role('option', new RegExp(modelName)).first());
          }
          if (screen.view === 'access') {
            if (phone) {
              await click(button('Choose access scope'));
              await ready(page.getByText('Workspace write', {exact: true}).last());
            } else {
              await click(page.locator('.composer-access-trigger'));
              await ready(role('dialog', 'Run access'));
            }
          }
          if (screen.background === 'custom') {
            await goto('/settings/appearance');
            await ready(heading('Appearance'));
            await act('choose background', () => page.getByLabel('Choose an image or GIF', {exact: true}).setInputFiles(
              new URL('../../frontends/graphical/shared/assets/backgrounds/red-fuji.webp', import.meta.url).pathname));
            await act('save the uploaded background', () => page.waitForFunction(() =>
              JSON.parse(localStorage.getItem('kanto.chat-background'))?.image.startsWith('data:image/webp;')));
            const preview = role('img', 'Chat background preview').and(page.locator('img[src^="data:image/webp;"]'));
            await ready(preview);
            await click(button('Back to app'));
            await ready(role('textbox', 'Message Kanto Bot'));
            await act('decode the uploaded background on the chat', () => page.waitForFunction(() => {
              const image = document.querySelector('img.kanto-wide-backdrop-art[src^="data:image/webp;"]');
              return image?.complete && image.naturalWidth > 0;
            }));
          }
        }
        if (screen.hover) {
          const actions = button('Open Helper').locator('..').locator('.sidebar-bot-action');
          await act('hold the hovered bot actions open', () => page.waitForFunction(() => {
            const row = document.querySelector('.sidebar-bot-row:hover');
            const actions = row?.querySelectorAll('.sidebar-bot-action');
            return actions?.length === 2 && [...actions].every(action => getComputedStyle(action).opacity === '1');
          }));
          assert.equal(await actions.count(), 2);
        } else {
          await act('move pointer off controls', () => page.mouse.move(0, 0));
        }
        if (screen.action !== 'agent-save'
          && !(screen.view === 'question' && screen.question === 'other' && !phone)
          && !(screen.view === 'retry-turn' && screen.phase === 'pending')
          && !(screen.view === 'browser-profiles' && screen.phase.endsWith('-pending'))) await screenshot();
        if (screen.view === 'paste' && screen.phase === 'peek') {
          const editor = role('textbox', 'Message Kanto Bot');
          const pill = button('Pasted · 42 lines');
          const peek = role('dialog', 'Pasted · 42 lines');
          await click(peek.getByRole('button', {name: 'Expand', exact: true}));
          assert((await editor.inputValue()).includes('tests/test_pipeline.py::test_window_41'));
          await editor.press('Control+z');
          await ready(pill);
          await click(pill);
          await click(peek.getByRole('button', {name: 'Remove', exact: true}));
          const draft = await editor.inputValue();
          if (screen.short) assert.match(draft, /to check it\.[ \t]*\nCheck the sample sizes\./);
          else assert(draft.endsWith('to check it. '));
          await act('remove paste chip with Remove', () => pill.waitFor({state: 'detached'}));
        }
        if (screen.view === 'mention' && screen.phase === 'chips') {
          await click(button('Send message'));
          await ready(page.getByText('I got both mentions.', {exact: true}).last());
          await act('finish the mentions reply', () => button('Stop generating').waitFor({state: 'detached'}));
        }
        if (screen.queueMessage) {
          const editor = role('textbox', 'Message Kanto Bot');
          const queue = role('list', 'Queued messages');
          await act('edit, remove, and drain the real queue', async () => {
            await queue.getByRole('button', {name: 'Edit', exact: true}).click();
            const edit = queue.getByRole('textbox', {name: 'Edit queued message'});
            await edit.fill('Confirm queued citations.');
            await edit.press('Enter');
            await ready(queue.getByText('Confirm queued citations.', {exact: true}));
            await editor.fill('Discard this queued draft.');
            await click(button('Queue message'));
            await queue.getByRole('listitem').filter({hasText: 'Discard this queued draft.'})
              .getByRole('button', {name: 'Remove', exact: true}).click();
            await editor.fill('Summarize the queued comparison.');
            await editor.press('Enter');
            await ready(queue.getByText('Summarize the queued comparison.', {exact: true}));
            assert.deepEqual(await queue.locator('.composer-queue-text').allTextContents(),
              ['Confirm queued citations.', 'Summarize the queued comparison.']);
            await editor.fill('Keep this separate draft.');
            assert(releaseBarWorker, 'the active run is waiting for its worker');
            releaseBarWorker();
            const thread = role('region', 'Conversation');
            await ready(thread.getByText('Queued citations checked.', {exact: true}));
            await ready(thread.getByText('Queued comparison summarized.', {exact: true}));
            await queue.waitFor({state: 'detached'});
            assert.equal(await editor.inputValue(), 'Keep this separate draft.');
            assert.deepEqual((await thread.locator('[data-message-role="user"]').allTextContents()).slice(-2),
              ['Confirm queued citations.', 'Summarize the queued comparison.']);
          });
        }
        if (screen.tapSwitch) {
          await act('hide the phone bar after the final worker finishes', async () => {
            await page.locator('.agent-switch-phone .agent-switch-toggle').tap();
            assert(releaseBarWorker, 'the worker still has a live model stream');
            releaseBarWorker();
            await page.locator('.agent-switch-phone').waitFor({state: 'detached'});
          });
        }
        if (screen.view === 'question' && screen.question === 'compact') {
          await click(button('Stop generating'));
          await ready(role('textbox', 'Message Kanto Bot'));
        } else if (screen.view === 'question' && !['answered', 'dismissed', 'stopped'].includes(screen.question)
          && (phone || screen.question !== 'other')) {
          await dismissQuestion();
        }
        if (screen.activity === 'live' || screen.notice === 'retry') {
          await click(button('Stop generating'));
          await act('finish the live review', () => button('Stop generating').waitFor({state: 'detached'}));
        }
        await act('browser module/hydration exceptions', () => {
          assert.equal(session.pageErrors.length, 0, session.pageErrors.join('\n\n'));
        });
      } catch (error) {
        session.failedStep = session.step;
        throw error;
      } finally {
        activityReview = false;
        holdReview = false;
        try {
          if (resetBrowserProfiles) await resetBrowserProfiles();
          if (barChat) {
            const {workers} = await ok('/api/agent/workers', {chat_id: barChat});
            for (const worker of workers) {
              if (['queued', 'running', 'waiting'].includes(worker.status)) {
                await ok('/api/agent/run/cancel', {run_id: worker.run_id});
              }
            }
          }
        } finally {
          if (!signal.aborted) session.step = 'close browser context';
          await closeContext(session);
        }
      }
      signal.throwIfAborted();
      console.log(`STEP ${screen.name} EXIT=0 (${Math.round(performance.now() - start)}ms)`);
      sessions.delete(screen);
    }, async (screen, error) => {
      const session = sessions.get(screen);
      sessions.delete(screen);
      const {step, failedStep, pageErrors, consoleErrors} = session;
      const details = pageErrors.length
        ? '\nBrowser exceptions:\n' + pageErrors.join('\n\n')
          + (consoleErrors.length ? '\nBrowser console (errors):\n' + consoleErrors.join('\n') : '')
        : '';
      const message = `${screen.name}: ${failedStep ?? step}: ${error.message.split('\n')[0]}`;
      failures.push(message + details);
      console.error(`STEP ${screen.name} EXIT=${error.name === 'ScreenTimeout' ? 124 : 1}: ${message}`);
      try {
        await deadline(closeContext(session), 5000, () => new Error("Couldn't close the browser context. Try again."));
      } catch (error) {
        console.error(`${screen.name}: ${error.message.split('\n')[0]}`);
      }
      await unlink(`${output}/${screen.layout}/${screen.name}.png`).catch(error => { if (error.code !== 'ENOENT') throw error; });
    });
  } catch (error) {
    // Shared setup failure belongs to each requested screen, not a false success.
    for (const screen of screens) failures.push(`${screen.name}: ${setup.step}: ${error.message.split('\n')[0]}`);
    console.error(failures.join('\n'));
  } finally {
    await writeFile(`${state}/failures.txt`, failures.length ? failures.join('\n') + '\n' : '');
    await deadline(closeBrowser(), 5000, () => new Error("Couldn't close the browser. Try again."));
    await new Promise(resolve => {
      model.close(resolve);
      // The daemon's browser can retain an idle connection to the local page.
      // Do not wait for that browser to stop before letting Python stop it.
      model.closeAllConnections();
    });
  }
  process.exitCode = failures.length ? 1 : 0;
  console.log(`${failures.length ? 'FAIL' : 'PASS'}: ${screens.length} requested screens; ${failures.length} failures.`);
}
