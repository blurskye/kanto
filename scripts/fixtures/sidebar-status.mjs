// Give real, authorized chats controlled response snapshots for visual coverage.
// No provider throttling, waits for a remote model, or application-side fixtures.
import assert from 'node:assert/strict';

const STATES = [
  ['Limited', 'limited'], ['Working', 'working'], ['Failed', 'failed'],
  ['New', 'done'], ['Idle', null], ['Question', 'question'], ['Bot ask', 'ask'],
];
const LABEL = {
  ask: 'Needs your OK', question: 'Needs an answer', limited: 'Usage limit',
  working: 'Working', failed: 'Failed', done: 'New',
};

function frame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x82, payload.length]), payload]);
  const header = Buffer.from([0x82, 126, 0, 0]);
  header.writeUInt16BE(payload.length, 2);
  return Buffer.concat([header, payload]);
}

export async function seedSidebarMatrix(page, ok, main, withBots) {
  const rows = [];
  const now = Math.floor(Date.now() / 1000);
  for (const [title, glyph] of STATES) {
    const id = await ok('/api/app/chat/create', {title});
    let bot;
    if (withBots || glyph === 'ask') {
      bot = await ok('/api/bots/create', {draft: {
        name: `${title} bot`, avatar_seed: `capture-status-${glyph ?? 'idle'}`,
        agent_id: main.id, provider: 'custom', model: 'capture-model',
      }});
      await ok('/api/chats/bots/add', {chat_id: id, bot_id: bot.id});
    }
    rows.push({id, title, glyph, bot});
  }
  const byId = new Map(rows.map(row => [row.id, row]));
  const byBot = new Map(rows.filter(row => row.bot).map(row => [row.bot.id, row]));
  function decorate(chat) {
    const row = byId.get(chat.id);
    if (!row) return chat;
    if (row.glyph === 'limited') return {...chat, limited: true};
    if (row.glyph === 'done') return {...chat, seen_through: 0, last_message_id: 1};
    return chat;
  }
  await page.route('**/api/app/chats', async route => {
    const response = await route.fetch();
    assert.equal(response.status(), 200);
    const chats = (await response.json()).filter(chat => byId.has(chat.id)).map(decorate);
    await route.fulfill({response, json: chats});
  });
  await page.route('**/api/conversations/page', async route => {
    const request = route.request().postDataJSON().request;
    if (request.group !== 'All' || request.query) return route.continue();
    const response = await route.fetch();
    assert.equal(response.status(), 200);
    const result = await response.json();
    const chats = result.chats.filter(chat => byId.has(chat.id)).map(decorate);
    await route.fulfill({response, json: {...result, chats}});
  });
  if (withBots) {
    await page.route('**/api/bots/list', async route => {
      const response = await route.fetch();
      assert.equal(response.status(), 200);
      const bots = (await response.json()).filter(bot => byBot.has(bot.id));
      // Input order intentionally puts both waiting bots last.
      bots.sort((a, b) => rows.indexOf(byBot.get(a.id)) - rows.indexOf(byBot.get(b.id)));
      await route.fulfill({response, json: bots});
    });
  }
  const feed = rows.flatMap(({id, title, glyph, bot}) => {
    let kind;
    if (glyph === 'ask') kind = {kind: 'bot_ask', ask_id: 'capture-bot-ask', run_id: 'capture-ask',
      bot_name: bot.name, action: 'Review the notes', command: null, scope: 'commands'};
    if (glyph === 'question') kind = {kind: 'question', question: {
      id: 'capture-question', chat_id: id, run_id: 'capture-question-run', tool_call_id: 'capture-choice',
      questions: [{question: 'Which notes should we use?', options: [{label: 'This week'}, {label: 'Last week'}]}],
      created_at: now, answers: null, answered_at: null, status: 'pending',
    }};
    if (glyph === 'failed') kind = {kind: 'failed_run', run_id: 'capture-failed', title,
      message: 'The review did not finish.', settled_at: now};
    const eventId = kind?.kind === 'failed_run' ? `run-failed:${kind.run_id}`
      : kind?.kind === 'bot_ask' ? `bot-ask:${kind.ask_id}`
      : kind?.kind === 'question' ? `question:${kind.question.id}` : null;
    return kind ? [{event_id: eventId, kind, bot_id: bot?.id ?? null,
      project_id: null, chat_id: id, since: now, seen: false}] : [];
  });
  await page.route('**/api/attention/list', route => route.fulfill({json: {count: feed.length, rows: feed}}));
  const working = rows.find(row => row.glyph === 'working');
  await page.route('**/api/events', route => route.fulfill({
    contentType: 'application/stream+json',
    body: Buffer.concat([
      frame({kind: 'attention_changed', count: feed.length}),
      frame({kind: 'run_changed', run_id: 'capture-working', chat_id: working.id, status: 'running', step: 'provider'}),
    ]),
  }));
  return rows;
}

export async function verifyStatus(row, glyph, idleLabel = 'Idle') {
  await row.waitFor({state: 'visible'});
  const marks = row.locator('.row-status-glyph');
  if (glyph) {
    await marks.and(row.getByRole('img', {name: LABEL[glyph], exact: true})).waitFor({state: 'visible'});
    assert.equal(await marks.getAttribute('data-state'), glyph);
  } else {
    assert.equal(await marks.count(), 0, `${idleLabel} has no status glyph`);
  }
}
