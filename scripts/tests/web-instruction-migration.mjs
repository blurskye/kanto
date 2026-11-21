// Fresh production-bundle acceptance against an owned, empty daemon. No mocks,
// inference, real user data, or persistent browser profile. Requires Playwright.
// node scripts/tests/web-instruction-migration.mjs PLAYWRIGHT_MODULE CHROME BUNDLE OUT
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {spawn} from 'node:child_process';
import {createServer} from 'node:net';
import {createHash} from 'node:crypto';
import {mkdir, mkdtemp, readFile, writeFile, open} from 'node:fs/promises';
import {resolve, join} from 'node:path';

const [modulePath, executablePath, bundleArg, outArg] = process.argv.slice(2);
assert(modulePath && executablePath && bundleArg && outArg, 'Expected PLAYWRIGHT_MODULE CHROME BUNDLE OUT');
const bundle = resolve(bundleArg), out = resolve(outArg);
await mkdir(out, {recursive: true});
const root = await mkdtemp(join(out, 'kanto-instructions-'));
await mkdir(join(root, 'home'));
const reservation = createServer();
await new Promise(r => reservation.listen(0, '127.0.0.1', r));
const port = reservation.address().port;
await new Promise(r => reservation.close(r));
const origin = `http://127.0.0.1:${port}`;
const env = {...process.env, HOME: join(root, 'home'), KANTO_DATA_DIR: join(root, 'data'),
  XDG_DATA_HOME: join(root, 'home', 'data'), XDG_CONFIG_HOME: join(root, 'home', 'config'),
  XDG_CACHE_HOME: join(root, 'home', 'cache'), DIOXUS_PUBLIC_PATH: join(bundle, 'public'),
  IP: '127.0.0.1', PORT: String(port)};
for (const key of Object.keys(env)) {
  if (/^KANTO_(DATABASE|BOOTSTRAP|CONFIG|STORAGE|VECTOR|WORKSPACE|SERVER_NAME|LIVE_PROVIDER)/.test(key)) delete env[key];
}
env.KANTO_SERVER_NAME = 'Fixture workstation';
const log = await open(join(root, 'daemon.log'), 'w');
const daemon = spawn(join(bundle, 'server'), [], {cwd: bundle, env, stdio: ['ignore', log.fd, log.fd]});
let browser, page;
const errors = [], evidence = [];
const delay = ms => new Promise(r => setTimeout(r, ms));
const request = async (path, body = {}, bound = true) => page.evaluate(async ({path, body, bound}) => {
  const headers = {'Content-Type': 'application/json'};
  if (bound) {
    const status = await fetch('/api/auth/status', {method: 'POST', headers, body: '{}'});
    const {binding} = await status.json();
    if (!binding) throw Error('Fixture session is not bound');
    headers['x-kanto-runtime'] = binding.runtime_id;
    headers['x-kanto-principal'] = binding.principal_id;
    headers['x-kanto-session'] = binding.session_id;
  }
  const response = await fetch(path, {method: 'POST', headers, body: JSON.stringify(body)});
  return {status: response.status, value: await response.json()};
}, {path, body, bound});
const load = async () => {
  const result = await request('/api/app/configuration/load');
  assert.equal(result.status, 200);
  return result.value;
};
const save = async configuration => {
  const result = await request('/api/app/configuration/save', {configuration});
  assert.equal(result.status, 200);
  return result.value;
};
const screen = name => page.screenshot({path: join(root, `${name}.png`), fullPage: true});
const button = name => page.getByRole('button', {name, exact: true});
const settle = async expression => page.waitForFunction(expression, null, {timeout: 20000});
// The appearance policy switches from SSR media queries to resolved Rust state
// after hydration; never edit a server-rendered control that hydration replaces.
const hydrated = () => settle("(()=>{const p=document.getElementById('kanto-appearance-policy');return p&&!p.textContent.includes('prefers-color-scheme')})()");
const navigate = async path => { await page.goto(origin + path); await hydrated(); };
const reloadPage = async () => { await page.reload(); await hydrated(); };
const chooseAgent = async panel => {
  await hydrated();
  await panel.getByRole('combobox', {name: /^Move to agent/}).selectOption(targetAgent);
};
let targetAgent;

try {
  for (let i = 0; i < 300; i++) {
    assert.equal(daemon.exitCode, null, 'Disposable daemon exited; inspect daemon.log');
    try { if ((await fetch(origin)).ok) break; } catch {}
    if (i === 299) throw Error('Disposable daemon did not start');
    await delay(100);
  }
  const {chromium} = createRequire(import.meta.url)(modulePath);
  browser = await chromium.launch({executablePath, headless: true});
  const context = await browser.newContext({viewport: {width: 1280, height: 900}});
  await context.route('**/*', route => {
    const url = new URL(route.request().url());
    if (['/api/v2/agent/run/start', '/api/v2/tasks/submit', '/api/agent/run/start', '/api/tasks/submit'].includes(url.pathname)) {
      errors.push('Unexpected inference request blocked');
      return route.abort();
    }
    return url.origin === origin ? route.continue() : route.abort();
  });
  page = await context.newPage();
  page.on('pageerror', error => errors.push(String(error)));
  await page.goto(origin);
  const token = (await readFile(join(root, 'data', 'initialization-token'), 'utf8')).trim();
  const setup = await request('/api/provider/setup/complete', {request: {
    initialization_token: token, username: 'instruction-fixture', password: 'disposable instruction fixture password',
  }}, false);
  assert.equal(setup.status, 200, 'First-owner setup must use the fixture initialization token');
  await page.goto(origin);
  // Setup may require ordinary sign-in; never inject app state or auth success.
  if (await page.locator('input[autocomplete="current-password"]').count()) {
    await page.locator('input[autocomplete="username"]').fill('instruction-fixture');
    await page.locator('input[autocomplete="current-password"]').fill('disposable instruction fixture password');
    await button('Sign in').click();
  }
  await settle("!!document.querySelector('button[aria-label=Settings]')");
  const initial = await load();
  assert.equal(initial.machine_name, 'Fixture workstation');
  while (initial.agents.length < 2) {
    const id = `instruction-fixture-${initial.agents.length}`;
    initial.agents.push({id, name: id, is_main_agent: true, is_subagent: false,
      description: '', icon: 'agent', provider: '', model: '', default_thinking_variant: 'Default', prompt: '', tail: null});
  }
  initial.agents[1].is_main_agent = true;
  initial.agents[1].provider = 'different-profile-provider';
  initial.agents[1].model = 'different-profile-model';
  await save(initial);
  targetAgent = initial.agents[0].id;

  for (const width of [1280, 393]) {
    await page.setViewportSize({width, height: width === 1280 ? 900 : 852});
    const seeded = await load();
    seeded.preferences.custom_instructions = `Shared fixture rule ${width}.`;
    seeded.agents[0].prompt = `Agent fixture rule ${width}.`;
    const before = await save(seeded);
    await navigate('/settings');
    await button('Rename machine').click();
    const machineName = page.getByRole('textbox', {name: 'Machine name', exact: true});
    await machineName.waitFor();
    assert.equal(await machineName.inputValue(), before.machine_name, 'Root settings prefill the daemon name');
    assert.equal(await button('Personalization').count(), 0);
    await screen(`machine-root-${width}`);
    assert.equal(await page.locator('textarea:not([inert] textarea)').count(), 0,
      'General preferences must not expose a prompt editor');
    await navigate('/settings/agents');
    const panel = page.getByRole('region', {name: 'Move shared instructions'});
    await panel.waitFor();
    await chooseAgent(panel);
    await button('Preview move').press('Enter');
    const combined = `${before.preferences.custom_instructions}\n\n${before.agents[0].prompt}`;
    assert.equal(await panel.getByLabel('Agent instructions after move', {exact: true}).inputValue(), combined);
    assert(await panel.getByLabel('Existing shared instructions', {exact: true}).evaluate(e => e.readOnly));
    assert.deepEqual(await load(), before, 'Preview cannot persist anything');
    await screen(`preview-${width}`);
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'Horizontal overflow');
    // Leaving the route without confirmation must preserve both source fields.
    await navigate('/settings');
    assert.deepEqual(await load(), before);
    await navigate('/settings/agents');
    await chooseAgent(panel);
    await button('Preview move').click();
    // A different authenticated client edits the shared configuration after preview.
    const competing = structuredClone(before);
    competing.preferences.display_name = `Concurrent owner edit ${width}`;
    const winner = await save(competing);
    let saves = 0;
    const count = req => { if (req.url().endsWith('/api/app/configuration/save')) saves++; };
    page.on('request', count);
    await button('Confirm move to agent').click();
    await settle("document.body.textContent.includes('Save not confirmed')");
    await delay(400);
    page.off('request', count);
    assert.equal(saves, 1, 'Conflict must not trigger automatic retries');
    assert.deepEqual(await load(), winner, 'Rejected move cannot partially change source or target');
    await screen(`conflict-${width}`);
    // Reload, review, then commit via the actual Rust component.
    await reloadPage();
    await chooseAgent(panel);
    await button('Preview move').click();
    await button('Confirm move to agent').click();
    await panel.waitFor({state: 'hidden'});
    const moved = await load();
    const expected = structuredClone(winner);
    expected.revision++;
    expected.preferences.custom_instructions = '';
    expected.agents[0].prompt = combined;
    assert.deepEqual(moved, expected, 'Exactly source and selected agent must change in one revision');
    const stale = await request('/api/app/configuration/save', {configuration: winner});
    assert.equal(stale.status, 409);
    assert.deepEqual(await load(), moved);
    await reloadPage();
    await button('Manage agents').waitFor();
    assert.equal(await panel.count(), 0, 'Confirmed migration remains gone after reload');
    await screen(`moved-${width}`);
    // A later machine rename must not resurrect instructions or overwrite the owner name.
    await navigate('/settings');
    await machineName.fill('   ');
    assert(await button('Save configuration').isDisabled());
    await machineName.fill('x'.repeat(65));
    assert(await button('Save configuration').isDisabled());
    await machineName.fill(`  Workstation ${width}  `);
    await button('Save configuration').click();
    await settle("document.body.textContent.includes('Saved selected settings')");
    const final = await load();
    assert.equal(final.preferences.custom_instructions, '');
    assert.equal(final.agents[0].prompt, combined);
    assert.equal(final.preferences.display_name, winner.preferences.display_name);
    assert.equal(final.machine_name, `Workstation ${width}`);
    assert.equal(await machineName.inputValue(), final.machine_name);
    await reloadPage();
    assert.equal(await machineName.inputValue(), final.machine_name, 'Rename persists across reload');
    await screen(`machine-renamed-${width}`);
    // Bot identity works before a provider is connected. An existing model pin
    // is not permission to replace it when the user picks another specialist.
    const pinned = {name: `Pinned bot ${width}`, icon: '🔭', instructions: 'Keep exact bot instructions.',
      agent_id: targetAgent, provider: 'offline-fixture', model: 'keep-model', thinking_variant: 'High',
      machine: '', ask_first: []};
    const created = await request('/api/bots/create', {draft: pinned});
    assert.equal(created.status, 200);
    const openBots = async () => {
      await navigate('/');
      if (width < 760) await button('Open navigation').click();
      await page.getByRole('tab', {name: 'Bots', exact: true}).click();
    };
    await openBots();
    await button(`Edit ${pinned.name}`).click();
    const editor = page.getByRole('dialog', {name: 'Bot settings', exact: true});
    await editor.getByLabel('Name', {exact: true}).fill(`Reviewed bot ${width}`);
    await editor.getByRole('button', {name: new RegExp(`^${initial.agents[1].name}`)}).click();
    assert.match(await editor.getByRole('button', {name: 'Bot model', exact: true}).textContent(), /keep-model/);
    assert.equal(await editor.getByLabel('Bot reasoning', {exact: true}).inputValue(), 'High');
    assert.match(await editor.textContent(), /not enforced yet/);
    assert.equal(await editor.getByRole('button', {name: /^Ask first|^Run freely/}).count(), 0);
    await screen(`bot-settings-${width}`);
    await editor.getByLabel('Standing instructions', {exact: true}).hover();
    await page.mouse.wheel(0, 600);
    await settle("(()=>{const e=document.querySelector('[aria-label=\"Bot permissions\"]');if(!e)return false;const r=e.getBoundingClientRect();return r.top>=56&&r.bottom<=innerHeight})()");
    await screen(`bot-settings-controls-${width}`);
    await editor.getByRole('button', {name: 'Save', exact: true}).click();
    await editor.waitFor({state: 'hidden'});
    const savedBots = await request('/api/bots/list');
    assert.equal(savedBots.status, 200);
    const updated = savedBots.value.find(bot => bot.id === created.value.id);
    assert.deepEqual(updated, {...created.value, name: `Reviewed bot ${width}`, agent_id: initial.agents[1].id});
    await openBots();
    await button(`Edit Reviewed bot ${width}`).click();
    assert.equal(await editor.getByLabel('Standing instructions', {exact: true}).inputValue(), pinned.instructions);
    assert.equal(await editor.getByLabel('Bot reasoning', {exact: true}).inputValue(), 'High');
    await editor.getByLabel('Bot reasoning', {exact: true}).selectOption('');
    await editor.getByRole('button', {name: 'Save', exact: true}).click();
    await editor.waitFor({state: 'hidden'});
    const explicitReasoning = await request('/api/bots/list');
    assert.deepEqual(explicitReasoning.value.find(bot => bot.id === created.value.id), {...updated, thinking_variant: ''});
    await button(width < 760 ? 'New bot' : 'Create bot').click();
    const fresh = page.getByRole('dialog', {name: 'New bot', exact: true});
    await fresh.getByLabel('Name', {exact: true}).fill(`New teammate ${width}`);
    await fresh.getByLabel('Name', {exact: true}).press('Tab');
    await settle("document.activeElement.id === 'bot-instructions'");
    await fresh.getByLabel('Standing instructions', {exact: true}).press('Shift+Tab');
    await settle("document.activeElement.id === 'bot-name'");
    await fresh.getByLabel('Standing instructions', {exact: true}).fill('Bot-local fixture instructions.');
    await fresh.getByRole('button', {name: 'Create bot', exact: true}).click();
    await fresh.waitFor({state: 'hidden'});
    const roster = await request('/api/bots/list');
    assert.equal(roster.status, 200);
    const newcomer = roster.value.find(bot => bot.name === `New teammate ${width}`);
    assert.equal(newcomer.instructions, 'Bot-local fixture instructions.');
    evidence.push({width, beforeRevision: before.revision, competingRevision: winner.revision,
      migratedRevision: moved.revision, finalRevision: final.revision, saveRequestsOnConflict: saves,
      machineName: {rootPrefilled: true, renamed: final.machine_name, reloaded: true, invalidSaveDisabled: true, ownerNamePreserved: true},
      botSetup: {created: true, edited: true, pinsPreserved: true, legacyApprovalPreserved: true, reasoningChangedExplicitly: true, reloaded: true, keyboardOrderBothDirections: true, controlsReachedByWheel: true}});
  }
  assert.deepEqual(errors, []);
  const serverHash = createHash('sha256').update(await readFile(join(bundle, 'server'))).digest('hex');
  await writeFile(join(root, 'result.json'), JSON.stringify({passed: true, serverHash, evidence, errors}, null, 2));
  console.log(`PASS: root machine rename/reload, instruction migration, and bot setup at both widths. Evidence: ${root}`);
} catch (error) {
  if (page) {
    await screen('failure').catch(() => {});
    await writeFile(join(root, 'failure.html'), await page.content()).catch(() => {});
  }
  await writeFile(join(root, 'failure.txt'), String(error));
  console.error(`FAIL: ${root}`);
  throw error;
} finally {
  if (browser) await browser.close();
  if (daemon.exitCode === null) {
    daemon.kill('SIGTERM');
    for (let i = 0; i < 50 && daemon.exitCode === null; i++) await delay(100);
    if (daemon.exitCode === null) daemon.kill('SIGKILL');
  }
  await log.close();
}
