// The daemon records the hidden display, so the display must only ever show the page: the
// one browser window stays fullscreen with no tab strip or toolbar, and new windows become
// tabs of it. Chromium shows an exit hint for a few seconds after entering fullscreen.
let fullscreenAt = 0;
let changes = Promise.resolve();
function ordered(action) {
  changes = changes.catch(() => {}).then(action);
  return changes;
}
async function fullscreen() {
  const windows = await chrome.windows.getAll({windowTypes: ['normal', 'popup', 'app']});
  const [main, ...others] = windows.sort((a, b) => a.id - b.id);
  for (const other of others) {
    const tabs = await chrome.tabs.query({windowId: other.id});
    for (const tab of tabs) await chrome.tabs.move(tab.id, {windowId: main.id, index: -1}).catch(() => {});
  }
  if (main && main.state !== 'fullscreen') {
    await chrome.windows.update(main.id, {state: 'fullscreen', focused: true});
    fullscreenAt = Date.now();
  }
  return {since: Date.now() - fullscreenAt};
}
self.kanto = message => ordered(async () => {
  if (message.op === 'fullscreen') return fullscreen();
  if (message.op === 'pages') {
    const targets = await chrome.debugger.getTargets();
    return {tabs: (await chrome.tabs.query({})).map(tab => ({id: tab.id,
      target: targets.find(target => target.tabId === tab.id)?.id,
      audible: !!tab.audible, muted: !!tab.mutedInfo?.muted}))};
  }
  if (message.op === 'mute') {
    await chrome.tabs.update(message.tab, {muted: message.muted});
    return {};
  }
  throw new Error('Unknown extension operation');
});
chrome.windows.onCreated.addListener(() => ordered(fullscreen).catch(console.error));
ordered(fullscreen).catch(console.error);
