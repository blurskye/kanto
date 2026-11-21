// Capture automation only; never bundled into the app. No seeded chats/providers.
import assert from 'node:assert/strict';
import {readFile, writeFile, unlink} from 'node:fs/promises';
import {createRequire} from 'node:module';
const [modulePath, executablePath, origin, state, output] = process.argv.slice(2);
const {chromium} = createRequire(import.meta.url)(modulePath);
const server = await chromium.launchServer({executablePath, headless: true, timeout: 30000,
  handleSIGTERM: false, handleSIGINT: false, handleSIGHUP: false});
// Playwright starts Chromium in its own process group. Retain its leader for the
// Python parent's last-resort cleanup if Node cannot finish closing it.
const pidFile = `${state}/capture-browser.pid`;
await writeFile(pidFile, String(server.process().pid));
let closing;
async function closeBrowser() {
  await (closing ??= server.close());
  await unlink(pidFile).catch(error => { if (error.code !== 'ENOENT') throw error; });
}
for (const signal of ['SIGTERM', 'SIGINT']) process.once(signal, () => {
  void closeBrowser().finally(() => process.exit(1));
});
const browser = await chromium.connect(server.wsEndpoint(), {timeout: 15000});
browser.on('disconnected', () => { if (!closing) process.exitCode = 1; });
const errors = [];
let page, shots = 0;
const button = name => page.getByRole('button', {name, exact: true});
const heading = (name, level = 1) => page.getByRole('heading', {name, level, exact: true});
const skip = (name, why) => console.log(`${name} skipped: ${why}`);

function screenReady(name) {
  // Screenshots see painted content even when an ancestor is inert/aria-hidden.
  const visible = element => element.checkVisibility({checkOpacity: true, checkVisibilityCSS: true});
  const painted = selector => [...document.querySelectorAll(selector)].some(visible);
  if (document.fonts.status !== 'loaded'
    || painted('[role="progressbar"], [aria-busy="true"], .animate-spin, .chat-loading-state')
    || [...document.querySelectorAll('p, .sk-empty')].some(element => visible(element)
      && /^(Loading…|Loading\.\.\.|Starting browser…)$/.test(element.textContent.trim()))
    || document.getAnimations().some(animation => animation.playState === 'running'
      && Number.isFinite(animation.effect.getComputedTiming().iterations)
      && animation.effect.target instanceof Element && visible(animation.effect.target))) return false;
  if (name === 's10-memory') return painted('[role="switch"][aria-label="Enable memory"]:enabled');
  if (name === 's08-agents') return [...document.querySelectorAll('button')]
    .some(element => visible(element) && !element.disabled && element.textContent.trim() === 'Add agent');
  if (name === 's08b-agent-detail') return painted('[role="switch"][aria-label="Use in chats"]:enabled');
  if (name === 'p07-tool-browser' || name === 'd09-panel-open') {
    return painted('.kanto-browser-surface[aria-busy="false"]')
      && (painted('.phone-new-tab, .kanto-browser-blank, canvas.kanto-browser-video:not(.kanto-browser-video-waiting)')
        || [...document.querySelectorAll('img.kanto-browser-frame')]
          .some(element => visible(element) && element.complete && element.naturalWidth > 0));
  }
  return true;
}

async function settle(name) {
  // Live browser streams never go network-idle. Require a positive screen-ready
  // state, continuously for 500ms, so a resource's first empty render cannot pass.
  let readySince;
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (await page.evaluate(screenReady, name)) {
      readySince ??= Date.now();
      if (Date.now() - readySince >= 500) return;
    } else readySince = undefined;
    await page.waitForTimeout(100);
  }
  throw new Error(`${name}: page did not become ready within 30 seconds`);
}

async function shot(layout, name, viewport = null) {
  try {
    await page.mouse.move(0, 0);
    await settle(name);
  } catch (error) {
    throw new Error(`${name}: page did not settle within 30 seconds`, {cause: error});
  }
  assert.deepEqual(errors, [], 'browser module/hydration exceptions');
  assert.equal(await page.evaluate(() => devicePixelRatio), 1);
  assert.deepEqual(page.viewportSize(), viewport ?? (layout === 'desktop'
    ? {width: 1440, height: 900} : {width: 390, height: 844}));
  await page.screenshot({path: `${output}/${layout}/${name}.png`, animations: 'disabled', timeout: 15000});
  console.log(`${name} ok`);
  shots++;
}

async function sidebarTabs(layout, names) {
  const tab = name => page.getByRole('tab', {name, exact: true});
  const selected = async name => {
    await page.waitForFunction(name => document.activeElement?.id === `sidebar-tab-${name}`
      && document.activeElement.getAttribute('aria-selected') === 'true', name);
    for (const view of ['Bots', 'Projects', 'Chats']) {
      assert.equal(await tab(view).getAttribute('aria-selected'), String(view === name));
      assert.equal(await tab(view).getAttribute('tabindex'), view === name ? '0' : '-1');
    }
  };
  await tab('Chats').click();
  await selected('Chats');
  for (const [key, view, capture] of [
    ['Home', 'Bots'], ['ArrowLeft', 'Bots', names[0]],
    ['ArrowRight', 'Projects', names[1]], ['ArrowRight', 'Chats'],
    ['ArrowRight', 'Chats'], ['ArrowLeft', 'Projects'], ['ArrowLeft', 'Bots'],
    ['End', 'Chats', names[2]],
  ]) {
    await page.keyboard.press(key);
    await selected(view);
    if (capture) await shot(layout, capture);
  }
  await page.keyboard.down('ArrowLeft');
  await selected('Projects');
  await page.keyboard.down('ArrowLeft');
  await settle();
  await selected('Projects');
  await page.keyboard.up('ArrowLeft');
  await tab('Projects').dispatchEvent('keydown', {key: 'Home', isComposing: true});
  await settle();
  await selected('Projects');
  console.log(`PASS: ${layout} sidebar bounded arrows, Home/End, focus, roving tabindex and composing/repeat guards.`);
}

const settings = [
  ['s01-general', 'general', 'General'], ['s02-chat', 'chat', 'Chat'],
  ['s03-appearance', 'appearance', 'Appearance'], ['s04-notifications', 'notifications', 'Notifications'],
  ['s05-shortcuts', 'shortcuts', 'Shortcuts'], ['s06-providers', 'providers', 'Providers'],
  ['s07-models', 'models', 'Models'], ['s08-agents', 'agents', 'Agents'],
  ['s09-bots', 'bots', 'Bots'], ['s10-memory', 'memory', 'Context & memory'],
  ['s11-media', 'media', 'Media & voice'], ['s12-usage', 'usage', 'Usage'],
  ['s13-tools', 'tools', 'Tools & permissions'], ['s14-extensions', 'extensions', 'Extensions & MCP'],
  ['s14b-skills', 'skills', 'Skills'], ['s15-hooks', 'hooks', 'Hooks'],
  ['s16-editor-terminal', 'editor-terminal', 'Editor & terminal'], ['s17-browser', 'browser', 'Browser'],
  ['s18-machines', 'machines', 'Machines'], ['s19-projects', 'projects', 'Projects'],
  ['s20-secrets', 'secrets', 'Secrets'], ['s21-network', 'network', 'Network'],
  ['s22-data', 'data', 'Data & updates'],
];

try {
  // Plain DOM regression checks in a separate page, never in the real app.
  const probe = await browser.newPage();
  await probe.setContent('<div aria-hidden="true"><div class="kanto-browser-surface" aria-busy="false"><div class="phone-new-tab" style="height:30px"></div><div role="progressbar">Loading...</div></div></div>');
  assert.equal(await probe.evaluate(screenReady, 'p07-tool-browser'), false, 'painted loading blocks capture despite aria-hidden');
  await probe.getByRole('progressbar', {includeHidden: true}).evaluate(element => element.remove());
  assert.equal(await probe.evaluate(screenReady, 'p07-tool-browser'), true, 'painted new-tab page is ready');
  await probe.setContent('<p>Memory settings are not loaded.</p>');
  assert.equal(await probe.evaluate(screenReady, 's10-memory'), false, 'uninitialized memory is not ready');
  await probe.setContent('<input type="checkbox" role="switch" aria-label="Enable memory">');
  assert.equal(await probe.evaluate(screenReady, 's10-memory'), true, 'loaded memory control is ready');
  await probe.close();
  console.log('PASS: painted loading and uninitialized memory block capture.');
  const context = await browser.newContext({viewport: {width: 1440, height: 900},
    deviceScaleFactor: 1, colorScheme: 'dark', serviceWorkers: 'block'});
  context.setDefaultTimeout(15000);
  context.setDefaultNavigationTimeout(30000);
  await context.route('**/*', route => new URL(route.request().url()).origin === origin
    ? route.continue() : route.abort());
  page = await context.newPage();
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(origin, {waitUntil: 'domcontentloaded'});
  await heading('Enter your setup code').waitFor();
  const token = (await readFile(`${state}/data/initialization-token`, 'utf8')).trim();
  await page.getByLabel('Setup code', {exact: true}).fill(token);
  await button('Continue').click();
  await heading('Create your account').waitFor();
  const password = 'disposable capture password';
  const setup = await context.request.post(`${origin}/api/provider/setup/complete`, {
    headers: {origin}, data: {request: {initialization_token: token, username: 'capture', password}},
  });
  assert.equal(setup.status(), 200, 'disposable owner creation');
  const status = await context.request.post(`${origin}/api/auth/status`, {headers: {origin}, data: {}});
  assert.equal(status.status(), 200);
  const {binding} = await status.json();
  const headers = {origin, 'x-kanto-runtime': binding.runtime_id,
    'x-kanto-principal': binding.principal_id, 'x-kanto-session': binding.session_id};
  assert.equal((await context.request.post(`${origin}/api/auth/logout`, {headers, data: {}})).status(), 200);
  await page.goto(`${origin}/enter`, {waitUntil: 'domcontentloaded'});
  await page.getByLabel('Username', {exact: true}).fill('capture');
  await page.getByLabel('Password', {exact: true}).fill(password);
  await button('Sign in').click();
  await button('Settings').waitFor({timeout: 30000});
  // Choose the real saved preference, not a screenshot-only CSS override.
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await heading('Appearance').waitFor();
  await page.getByRole('group', {name: 'Color scheme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await settle();
  await button('Back to app').click();
  await page.locator('.composer-stage').waitFor();
  assert.equal(await page.locator('.composer-stage').getByText('Connect a model provider in Settings to start chatting.', {exact: true}).count(), 0);
  const art = page.locator('.kanto-wide-backdrop-art');
  await art.waitFor();
  await art.locator('canvas[data-painted="true"]').waitFor();
  assert.equal(await page.locator('img.kanto-wide-backdrop-art').count(), 0);
  assert.equal(await page.evaluate(() => localStorage.getItem('kanto.chat-background')), null);
  await shot('desktop', 'd01-empty-chat');
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByRole('group', {name: 'Color scheme', exact: true}).getByRole('button', {name: 'Light', exact: true}).click();
  await button('Back to app').click();
  await shot('desktop', 'd01-empty-chat-light');
  await page.setViewportSize({width: 1200, height: 900});
  await shot('desktop', 'd01-empty-chat-light-resized', {width: 1200, height: 900});
  await page.setViewportSize({width: 1440, height: 900});
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByRole('group', {name: 'Color scheme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await button('Back to app').click();
  await page.setViewportSize({width: 1200, height: 900});
  await shot('desktop', 'd01-empty-chat-dark-resized', {width: 1200, height: 900});
  await page.setViewportSize({width: 1440, height: 900});
  console.log('PASS: bundled default paints a canvas in both themes and resized panes.');
  await page.locator('.composer-access-trigger').click();
  const accessMenu = page.getByRole('dialog', {name: 'Run access', exact: true});
  await accessMenu.getByText('Full access', {exact: true}).waitFor();
  assert.equal(await accessMenu.getByText('Read only', {exact: true}).count(), 1);
  assert.equal(await accessMenu.getByText('Unrestricted', {exact: true}).count(), 0);
  await shot('desktop', 'access-menu');
  await accessMenu.press('Escape');
  for (const name of ['d02-chat-tools', 'd02b-chat-tools-full', 'd02c-chat-compressed',
    'd03-thinking-full', 'd03b-thinking-compressed', 'd04-codemode-script']) {
    skip(name, 'needs chat history and model output');
  }
  assert.equal(await button('Choose agent, model and effort').count(), 0, 'no connected provider');
  await button('Connect a provider').click();
  await heading('Providers').waitFor();
  assert.equal(new URL(page.url()).pathname, '/settings/providers');
  await shot('desktop', 's06-providers');
  console.log('PASS: Connect a provider opens Providers for the current machine.');
  await button('Back to app').click();
  skip('d05-model-picker', 'no provider configured; connected picker covered by isolated tests');
  // A project picker is usable even with no saved projects.
  await button('Choose project').click();
  await shot('desktop', 'd06-dropdown');
  await button('Open folder…').click();
  await page.getByRole('dialog', {name: 'Open directory', exact: true}).waitFor();
  await page.getByLabel('Project directory', {exact: true}).waitFor();
  await button('Cancel').click();
  await page.getByRole('tab', {name: 'Projects', exact: true}).click();
  await button('Create project').click();
  await page.getByRole('dialog', {name: 'Create project', exact: true}).waitFor();
  await page.getByLabel('Project name', {exact: true}).waitFor();
  await button('Cancel').click();
  console.log('PASS: Open folder opens the directory form; project management opens Create project.');
  await button('Open workspace sidebar').click();
  await heading('Open a surface', 2).waitFor();
  await shot('desktop', 'd10-panel-empty');
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Browser B', exact: true}).click();
  await shot('desktop', 'd09-panel-open');
  await button('Close workspace sidebar').click();
  await sidebarTabs('desktop', ['d11-sidebar-bots', 'd12-sidebar-projects', 'd14-sidebar-chats']);
  skip('d13-sidebar-project-open', 'no saved project to open');
  skip('d15-sidebar-hover-gaze', 'no saved bot to hover');
  await button('Dashboard').click();
  await heading('Dashboard').waitFor();
  await shot('desktop', 'd16-dashboard');
  await shot('desktop', 'd16b-dashboard-empty');
  // Isolated transport scenario only: no account is installed and no reset reaches a provider.
  await button('Dashboard').click();
  await heading('Dashboard').waitFor({state: 'hidden'});
  await settle();
  const resetNow = Math.floor(Date.now() / 1000);
  const resetAccount = {account_id: 'Personal', provider_id: 'openai', label: 'Personal', enabled: true,
    plan: null, cached_usage: null, unpriced_credit_quantity: null,
    reset_support: {status: 'supported', protocol: 'test'}, latest_reset: null,
    quota: {provider_id: 'openai', account_id: 'Personal', verified_subject: null, revision: 7,
      observed_at: resetNow, fresh_until: resetNow + 3600, source: 'test', ordinary_usage_allowed: false,
      available_reset_count: 1, windows: [{window: {id: 'weekly', label: 'Weekly', kind: 'requests',
        period: {kind: 'weekly'}}, unit: 'requests', semantics: 'test', model_ids: [], operation: null}],
      benefits: [{id: 'benefit', expires_at: resetNow + 86400, affected_windows: ['weekly'], available: true}]}};
  const resetFeed = {count: 2, rows: [
    {event_id: 'quota:not-an-account', kind: {kind: 'quota_low', account_id: 'Personal',
      window: 'Weekly', used_percent: 100, resets_at: null}},
    {event_id: 'reset:not-a-benefit', kind: {kind: 'reset_expiring', account_id: 'Personal',
      benefit_id: 'benefit', expires_at: resetNow + 86400}},
  ].map(row => ({...row, bot_id: null, project_id: null, chat_id: null, since: 0, seen: false}))};
  const feedRoute = route => route.fulfill({json: resetFeed});
  const accountsRoute = route => route.fulfill({json: [resetAccount]});
  let resetOperation, resetSpends = 0, releaseReset;
  let resetGate = new Promise(resolve => { releaseReset = resolve; });
  const resetRoute = async route => {
    const data = route.request().postDataJSON();
    if (route.request().url().endsWith('/redeem')) {
      resetSpends++;
      assert.equal(data.request.provider_id, 'openai');
      assert.equal(data.request.account_id, 'Personal');
      assert.equal(data.request.expected_quota_revision, 7);
      assert.ok(data.request.operation_id);
      resetOperation = {...data.request, quota_revision: 7, state: 'checking_outcome', revision: 1, updated_at: resetNow};
      delete resetOperation.expected_quota_revision;
      await resetGate;
      resetAccount.latest_reset = resetOperation;
    } else assert.equal(data.operation_id, resetOperation.operation_id);
    await route.fulfill({json: resetOperation});
  };
  await page.route('**/api/attention/list', feedRoute);
  await page.route('**/api/provider/usage/accounts', accountsRoute);
  await page.route('**/api/provider/reset/**', resetRoute);
  await button('Dashboard').click();
  await button('Use reset').first().waitFor();
  assert.deepEqual(await page.locator('.need-actions').allTextContents(), ['UsageUse reset', 'IgnoreUse reset']);
  await shot('desktop', 'd16-reset-eligible-dark');
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByRole('group', {name: 'Color scheme', exact: true}).getByRole('button', {name: 'Light', exact: true}).click();
  await button('Back to app').click();
  await button('Use reset').first().waitFor();
  await shot('desktop', 'd16-reset-eligible-light');
  await button('Use reset').first().click();
  await page.waitForFunction(() => [...document.querySelectorAll('.dash-reset')].every(b => b.disabled));
  assert.equal(await button('Usage').isEnabled(), true);
  releaseReset();
  await button('Use reset').first().waitFor({state: 'detached'});
  assert.equal(await page.locator('.need').count(), 2, 'uncertain reset keeps both rows');
  await button('Dashboard').click();
  await heading('Dashboard').waitFor({state: 'hidden'});
  await settle();
  await button('Dashboard').click();
  await button('Usage').waitFor();
  await settle();
  assert.equal(await button('Use reset').count(), 0);
  assert.equal(resetSpends, 1, 're-entry never mints a second spend');
  console.log('PASS: dashboard reset identity, action order, pending guard and uncertain re-entry.');
  await page.unroute('**/api/attention/list', feedRoute);
  await page.unroute('**/api/provider/usage/accounts', accountsRoute);
  await page.unroute('**/api/provider/reset/**', resetRoute);
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByRole('group', {name: 'Color scheme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await button('Back to app').click();
  await button('Earlier day').click();
  await heading('Yesterday', 2).waitFor();
  await shot('desktop', 'd16c-dashboard-yesterday');
  skip('d16d-dashboard-zoomout', 'no scheduled activity to compare');
  skip('d16e-dashboard-midpan', 'no scheduled activity to compare');
  await button('Settings').click();
  for (const [name, slug, title] of settings) {
    await page.locator(`#settings-destination-${slug}`).click();
    await heading(title).waitFor();
    await shot('desktop', name);
    if (name === 's08-agents') {
      await page.getByRole('button', {name: /Sisyphus/}).click();
      await heading('Sisyphus').waitFor();
      await shot('desktop', 's08b-agent-detail');
      await button('Cancel').click();
      await heading('Agents').waitFor();
    }
  }
  for (const [name, why] of [
    ['s06b-provider-detail', 'no provider configured'], ['s07b-pool-detail', 'no model pool'],
    ['s09b-bot-detail', 'no saved bot'],
    ['s09c-bot-detail-engine-vm', 'no saved bot'], ['s09d-bot-connection-detail', 'no bot connection'],
    ['s14c-skill-detail', 'no installed skill'], ['s14d-skill-install', 'would fetch an external git source'],
    ['s15b-hook-detail', 'no saved hook'], ['s19b-project-detail', 'no saved project'],
  ]) skip(name, why);
  // Add-provider dialogs are safe to inspect; never submit a connection.
  await page.locator('#settings-destination-providers').click();
  await button('Add provider').click();
  await shot('desktop', 's06c-add-connection');
  await page.getByRole('dialog').getByRole('button', {name: 'Claude', exact: true}).click();
  await shot('desktop', 's06d-add-connection-method');
  await button('Cancel').click();
  await page.getByRole('alertdialog', {name: 'Close without saving?', exact: true})
    .getByRole('button', {name: 'Close', exact: true}).click();
  await button('Back to app').click();

  // Exercise background choices through the real settings on disposable data.
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByRole('radio', {name: 'Plain', exact: true}).click();
  await button('Back to app').click();
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Settings').waitFor();
  assert.equal(await page.evaluate(() => localStorage.getItem('kanto.chat-background')), 'null');
  assert.equal(await art.count(), 0);
  await shot('desktop', 'd01-empty-chat-cleared-default');
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await page.getByLabel('Choose an image or GIF', {exact: true}).setInputFiles({
    name: 'red-fuji.webp', mimeType: 'image/webp',
    buffer: await readFile(new URL('../../frontends/graphical/shared/assets/backgrounds/red-fuji.webp', import.meta.url)),
  });
  const opacity = page.getByRole('slider', {name: 'Background opacity', exact: true});
  await opacity.waitFor();
  await opacity.press('End');
  await button('Back to app').click();
  await page.reload({waitUntil: 'domcontentloaded'});
  await art.waitFor();
  await art.evaluate(image => image.decode());
  assert.match(await art.getAttribute('src'), /^data:image\/webp;base64,/);
  assert.equal(await art.evaluate(image => getComputedStyle(image).opacity), '1');
  await shot('desktop', 'd01-empty-chat-custom');
  await button('Settings').click();
  await page.locator('#settings-destination-appearance').click();
  await button('Remove').click();
  await button('Back to app').click();
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Settings').waitFor();
  assert.equal(await page.evaluate(() => localStorage.getItem('kanto.chat-background')), 'null');
  assert.equal(await art.count(), 0);
  await shot('desktop', 'd01-empty-chat-cleared-custom');
  console.log('PASS: wide default, custom opacity and explicit clears survive reload without saving a default.');

  // Release the desktop's browser view before the phone takes the same session.
  const cookies = (await context.storageState()).cookies;
  await context.close();
  // A separate touch context exercises narrow first hydration, not only resizing.
  const phone = await browser.newContext({viewport: {width: 390, height: 844},
    deviceScaleFactor: 1, isMobile: true, hasTouch: true, colorScheme: 'dark',
    storageState: {cookies, origins: []}, serviceWorkers: 'block'});
  phone.setDefaultTimeout(15000);
  phone.setDefaultNavigationTimeout(30000);
  await phone.route('**/*', route => new URL(route.request().url()).origin === origin
    ? route.continue() : route.abort());
  page = await phone.newPage();
  page.on('pageerror', error => errors.push(error.message));
  // Isolated failed sidebar read: no server data or production fault switch.
  let failedReads = 0;
  const failedPage = route => { failedReads++; return route.abort('failed'); };
  await page.route('**/api/conversations/page', failedPage);
  await page.goto(origin, {waitUntil: 'domcontentloaded'});
  await button('Open navigation').waitFor();
  await shot('phone', 'p01-chat');
  skip('p02-chat-tools', 'needs chat history and model output');
  await button('Open navigation').click();
  await sidebarTabs('phone', ['p03-nav-bots', 'p04-nav-projects', 'p05-nav-chats']);
  assert.ok(failedReads >= 2, 'failed sidebar read gets one quiet retry');
  const chats = page.getByRole('region', {name: 'Chats', exact: true});
  assert.equal(await chats.getByRole('button', {name: 'Refresh', exact: true}).count(), 0);
  assert.doesNotMatch(await chats.innerText(), /Could not load chats|Couldn't load more chats|No chats yet/);
  await page.unroute('**/api/conversations/page', failedPage);
  console.log('PASS: failed cold sidebar reads stay quiet without an empty-success message.');
  await button('Dashboard').click();
  await heading('Dashboard').waitFor();
  await shot('phone', 'p12-dashboard');
  // Reuse the isolated reset transport for the compact footer, never a real account.
  resetAccount.latest_reset = null;
  resetSpends = 0;
  resetGate = new Promise(resolve => { releaseReset = resolve; });
  await page.route('**/api/attention/list', feedRoute);
  await page.route('**/api/provider/usage/accounts', accountsRoute);
  await page.route('**/api/provider/reset/**', resetRoute);
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Open navigation').click();
  await button('Dashboard').click();
  await button('Use reset').first().waitFor();
  assert.deepEqual(await page.locator('.pd-actions').allTextContents(), ['UsageUse reset', 'IgnoreUse reset']);
  await shot('phone', 'p12-dashboard-reset-eligible-dark');
  await button('Back from dashboard').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Light', exact: true}).click();
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open navigation').click();
  await button('Dashboard').click();
  await button('Use reset').first().waitFor();
  await shot('phone', 'p12-dashboard-reset-eligible-light');
  await button('Use reset').first().click();
  await page.waitForFunction(() => [...document.querySelectorAll('.pd-reset')].every(b => b.disabled));
  assert.equal(await button('Usage').isEnabled(), true);
  assert.equal(await button('Ignore').isEnabled(), true);
  await button('Back from dashboard').click();
  await button('Open navigation').click();
  await button('Dashboard').click();
  assert.equal(await button('Use reset').first().isDisabled(), true);
  releaseReset();
  await button('Use reset').first().waitFor({state: 'detached'});
  assert.equal(await page.locator('.pd-need').count(), 2);
  assert.equal(resetSpends, 1);
  console.log('PASS: compact dashboard reset order, exact-account request once and pending re-entry.');
  await page.unroute('**/api/attention/list', feedRoute);
  await page.unroute('**/api/provider/usage/accounts', accountsRoute);
  await page.unroute('**/api/provider/reset/**', resetRoute);
  skip('p13-dashboard-sheet', 'no question awaiting an answer');
  skip('p14-dashboard-timeline-pinch', 'no scheduled activity to compare');
  await button('Back from dashboard').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await heading('Appearance').waitFor();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await shot('phone', 'p15-settings-appearance');
  await button('Back to settings').click();
  await button('General').click();
  await heading('General').waitFor();
  const chatSettings = page.getByRole('region', {name: 'Chat', exact: true});
  assert.deepEqual(await page.locator('.phone-general-controls > h2').allTextContents(), ['Chat', 'Confirmations', 'Developer']);
  assert.deepEqual(await chatSettings.locator('.sk-row-title').allTextContents(),
    ['Send with', 'Expand reasoning', 'Response stats', 'Context sent to the model']);
  const moreSettings = page.locator('.phone-settings-general-more');
  assert.equal(await moreSettings.locator('[role="switch"][aria-label="Developer mode"], [role="switch"][aria-label="Show response stats line"], [role="switch"][aria-label="Show all context injection"]').count(), 0);
  assert.equal(await page.getByRole('region', {name: 'Confirmations', exact: true}).getByRole('switch', {name: 'Ask before deleting a chat', exact: true}).count(), 1);
  assert.equal(await page.getByRole('region', {name: 'Developer', exact: true}).getByRole('switch', {name: 'Developer mode', exact: true}).count(), 1);
  console.log('PASS: compact General section placement and no duplicate visibility switches in More.');

  await moreSettings.locator('summary').first().click();
  await page.getByRole('group', {name: 'Thinking', exact: true}).getByRole('button', {name: 'Compact', exact: true}).click();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.device-experience.json'))?.chat.thinking === 'compact');
  await moreSettings.locator('summary').first().click();
  await page.reload({waitUntil: 'domcontentloaded'});
  await heading('General').waitFor();
  assert.equal(await page.getByRole('switch', {name: 'Expand received reasoning', exact: true}).isChecked(), false);
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('kanto.device-experience.json')).chat.thinking), 'compact');
  await page.getByRole('switch', {name: 'Expand received reasoning', exact: true}).check();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.device-experience.json')).chat.thinking === 'full');
  await page.getByRole('switch', {name: 'Expand received reasoning', exact: true}).uncheck();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.device-experience.json')).chat.thinking === 'compressed');
  console.log('PASS: Expand reasoning preserves Compact until changed and saves Full/Compressed through device Chat.');

  await page.getByRole('switch', {name: 'Show response stats line', exact: true}).check();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.transcript-visibility'))?.showStats === true);
  console.log('PASS: Response stats saves through transcript visibility.');
  await page.getByRole('switch', {name: 'Show all context injection', exact: true}).check();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.transcript-visibility')).showContextInjection === true);
  console.log('PASS: Context sent to the model saves through transcript visibility.');
  await page.getByRole('switch', {name: 'Ask before deleting a chat', exact: true}).uncheck();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('kanto.general'))?.confirm_delete === false);
  console.log('PASS: Ask before deleting a chat saves the existing General confirmation.');
  await page.getByRole('switch', {name: 'Developer mode', exact: true}).check();
  await page.waitForFunction(() => localStorage.getItem('kanto.developer') === 'true');
  console.log('PASS: Developer mode saves through the existing developer owner.');
  await page.reload({waitUntil: 'domcontentloaded'});
  await heading('General').waitFor();
  for (const name of ['Show response stats line', 'Show all context injection', 'Developer mode']) {
    assert.equal(await page.getByRole('switch', {name, exact: true}).isChecked(), true);
  }
  assert.equal(await page.getByRole('switch', {name: 'Ask before deleting a chat', exact: true}).isChecked(), false);
  await chatSettings.evaluate(element => element.scrollIntoView({block: 'start'}));
  await shot('phone', 's01-general');
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open tools').click();
  await heading('Open a surface', 2).waitFor();
  await shot('phone', 'p11-new-tab');
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Browser', exact: true}).click();
  // Compact browser extras belong only in More. This is the capture's private
  // sandbox, not a live profile; no external page or provider is contacted.
  assert.equal(await page.locator('.phone-address button:not(.phone-address-action), .phone-address details, .phone-address .kanto-browser-files').count(), 0);
  assert.equal(await page.locator('.kanto-browser-status').count(), 0);
  assert.equal(await page.getByRole('list', {name: 'Recent pages', exact: true}).count(), 0, 'unused browser stays blank');
  await shot('phone', 'p07-tool-browser');
  await button('Tools, 1 open').click();
  await shot('phone', 'p06-tools-sheet');
  await page.getByRole('dialog', {name: 'Tools', exact: true}).press('Escape');
  await button('More').click();
  await shot('phone', 'p06b-tool-menu');
  await button('Browser settings').click();
  const browserSettings = page.getByRole('dialog', {name: 'Browser settings', exact: true});
  await browserSettings.waitFor();
  assert.equal(await browserSettings.getByRole('combobox', {name: 'Browser profile', exact: true}).count(), 1);
  await browserSettings.getByRole('button', {name: 'Agent access: Use', exact: true}).click();
  await page.waitForFunction(() => document.querySelector('[aria-label="Agent access: Use"]')?.getAttribute('aria-pressed') === 'true');
  await browserSettings.press('Escape');
  await button('More').click();
  const takeover = page.waitForRequest(request => request.url().endsWith('/api/browser/session')
    && request.postDataJSON()?.request?.action?.control === 'take');
  await button('Take control').click();
  await takeover;
  await button('More').click();
  await button('Page keyboard').click();
  await page.getByRole('textbox', {name: 'Text for the page', exact: true}).waitFor();
  await button('More').click();
  await button('Page keyboard').click();
  assert.equal(await page.getByRole('textbox', {name: 'Text for the page', exact: true}).isVisible(), false);
  console.log('PASS: compact browser has one address pill, no caption, settings and keyboard in More, and scoped takeover.');
  await button('Back to chat').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Light', exact: true}).click();
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open tools').click();
  await shot('phone', 'p07-tool-browser-light');
  await button('More').click();
  await shot('phone', 'p06b-tool-menu-light');
  await page.getByRole('dialog', {name: 'More', exact: true}).press('Escape');
  await button('Back to chat').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open tools').click();

  // Isolated browser views only: visits enter through the normal verified client read,
  // never by seeding preferences or navigating to an external website.
  const phoneAuth = await (await phone.request.post(`${origin}/api/auth/status`, {headers: {origin}, data: {}})).json();
  const phoneHeaders = {origin, 'x-kanto-runtime': phoneAuth.binding.runtime_id,
    'x-kanto-principal': phoneAuth.binding.principal_id, 'x-kanto-session': phoneAuth.binding.session_id};
  const browserReply = await (await phone.request.post(`${origin}/api/browser/session`, {
    headers: phoneHeaders, data: {request: {profile: 'sandbox', action: {action: 'view'}}},
  })).json();
  assert.ok(browserReply.Ok, 'private browser is running');
  const visited = 'https://en.wikipedia.org/wiki/Web_browser';
  const fakeView = {...browserReply.Ok, revision: 1000000, agent_grant: 'read_only', input_owner: 'agent', input_lease: null,
    url: visited, title: 'Wikipedia', tabs: [{...browserReply.Ok.tabs.find(tab => tab.active), url: visited, loading: false, icon: null}]};
  const browserInputs = [];
  const fakeBrowser = async route => {
    const request = route.request();
    assert.equal(request.headers()['x-kanto-runtime'], phoneAuth.binding.runtime_id);
    assert.equal(request.headers()['x-kanto-principal'], phoneAuth.binding.principal_id);
    const {profile, action} = request.postDataJSON().request;
    assert.equal(profile, 'sandbox');
    if (action.action === 'control') {
      fakeView.input_owner = action.control === 'take' ? 'person' : 'agent';
      fakeView.input_lease = action.control === 'take' ? Array(16).fill(7) : null;
    }
    if (action.action === 'input') browserInputs.push(action);
    if (action.action === 'resize') {
      fakeView.viewport_width = action.width; fakeView.viewport_height = action.height;
    }
    await route.fulfill({json: {Ok: {...fakeView, revision: ++fakeView.revision}}});
  };
  await page.route('**/api/browser/session', fakeBrowser);
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Open tools').click();
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Browser', exact: true}).click();
  await page.waitForFunction(url => localStorage.getItem('kanto.browser-recent')?.includes(url), visited);
  fakeView.url = 'about:blank'; fakeView.tabs[0].url = 'about:blank';
  await button('More').click();
  await button('Close tab').click();
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Browser', exact: true}).click();
  await page.getByRole('list', {name: 'Recent pages', exact: true}).waitFor();
  await shot('phone', 'p07-tool-browser-recent');
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Open tools').click();
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Browser', exact: true}).click();
  const recentList = page.getByRole('list', {name: 'Recent pages', exact: true});
  await recentList.waitFor();
  assert.equal(await recentList.getByRole('button').count(), 1, 'close and reload retain only the visited page');
  assert.equal(await recentList.locator('img').count(), 0, 'local marks do not fetch third-party icons');
  await button('Back to chat').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Light', exact: true}).click();
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open tools').click();
  await shot('phone', 'p07-tool-browser-recent-light');
  const recentNavigation = page.waitForRequest(request => request.url().endsWith('/api/browser/session')
    && request.postDataJSON()?.request?.action?.command?.action === 'navigate');
  await recentList.getByRole('button').click();
  await (await recentNavigation).response();
  assert.deepEqual(browserInputs.find(action => action.command.action === 'navigate'), {
    action: 'input', lease: Array(16).fill(7), command: {action: 'navigate', url: visited},
  }, 'Recent row takes control then uses existing scoped navigation');
  console.log('PASS: Recent records verified visits, survives tab close/reload, uses local marks and navigates with the held lease.');
  await button('Back to chat').click();
  await button('Open navigation').click();
  await button('Settings').click();
  await button('Appearance').click();
  await page.getByRole('group', {name: 'Theme', exact: true}).getByRole('button', {name: 'Dark', exact: true}).click();
  await button('Back to settings').click();
  await button('Back to app').click();
  await button('Open tools').click();
  await button('Tools, 1 open').click();
  await page.getByRole('group', {name: 'Open a new tool', exact: true}).getByRole('button', {name: 'Subagents', exact: true}).click();
  await page.getByText('Agents this chat starts appear here.', {exact: true}).waitFor();
  await shot('phone', 'p10-tool-subagents');
  // Create only an empty conversation through the normal private API; no runs or providers.
  const emptyChat = await (await phone.request.post(`${origin}/api/app/chat/create`, {
    headers: phoneHeaders, data: {title: 'Empty chat'},
  })).json();
  assert.ok(Number.isInteger(emptyChat) && emptyChat > 0);
  await page.reload({waitUntil: 'domcontentloaded'});
  await button('Open navigation').click();
  await page.getByRole('tab', {name: 'Chats', exact: true}).click();
  await page.locator(`.chat-link[data-chat-id="${emptyChat}"]`).click();
  await button('Open tools').click();
  await page.getByRole('group', {name: 'Open a surface', exact: true}).getByRole('button', {name: 'Subagents', exact: true}).click();
  await page.getByText('No subagents in this conversation yet.', {exact: true}).waitFor();
  await shot('phone', 'p10-tool-subagents-existing-empty');
  console.log('PASS: compact subagents distinguish drafts from authorized existing-empty conversations.');
  skip('p08-tool-terminal', 'needs an explicitly selected project');
  skip('p09-tool-editor', 'needs a project file');
  skip('p16-chat-codemode-script', 'needs chat history and model output');
  assert.deepEqual(errors, [], 'browser module/hydration exceptions');
  console.log(`PASS: ${shots} real web screenshots; desktop 1440x900, phone 390x844, dark, 1x; no providers configured or called.`);
} catch (error) {
  if (page) console.error(await page.locator('body').ariaSnapshot().catch(() => 'Page closed'));
  throw error;
} finally {
  await closeBrowser();
}
