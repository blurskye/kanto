// Browser acceptance scenario used by web-goal-status.mjs with KANTO_WORKER_CHECK=1.
// All inference is an owned loopback protocol fixture, never a live provider.
import assert from 'node:assert/strict';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
export const requests=[];
const marker='verified browser worker marker\n';
const pause=ms=>new Promise(r=>setTimeout(r,ms));
export function configure(config) {
  const main=config.agents.find(a=>a.is_main_agent);
  config.preferences.subagents_enabled=true;
  config.preferences.custom_instructions='FROZEN_COMMON_WORKER_RULES';
  main.prompt='PARENT_ONLY_ROLE';
  config.agents.push({...main,id:'fixture-worker',name:'Fixture worker',is_main_agent:false,is_subagent:true,provider:'custom',model:'goal-fixture',default_thinking_variant:'Default',prompt:'FROZEN_SELECTED_WORKER_ROLE. Perform only the delegated assignment and verify the actual result.'});
}
export async function infer(body,res) {
  requests.push(body);
  assert(requests.length<=12,'Unexpected inference replay');
  const users=body.messages.filter(m=>m.role==='user');
  const child=users.some(m=>JSON.stringify(m.content).includes('CHILD_ASSIGNMENT'));
  const stop=users.some(m=>JSON.stringify(m.content).includes('STOP_FIXTURE'));
  const boundary=body.messages.findLastIndex(m=>m.role==='user' && /ROOT_WORKER_FIXTURE|STOP_FIXTURE|CHILD_ASSIGNMENT/.test(JSON.stringify(m.content)));
  assert(boundary>=0,'Assignment missing from native context');
  const results=body.messages.slice(boundary+1).filter(m=>m.role==='tool');
  let delta, finish='stop';
  const tool=(name,args)=>{
    finish='tool_calls';
    return {tool_calls:[{index:0,id:`call-${requests.length}`,type:'function',function:{name,arguments:JSON.stringify(args)}}]};
  };
  const context=JSON.stringify(body.messages);
  assert(context.includes('FROZEN_COMMON_WORKER_RULES'),'Frozen common rules missing');
  if(child) {
    assert(context.includes('FROZEN_SELECTED_WORKER_ROLE'),'Worker identity missing');
    assert(!context.includes('PARENT_ONLY_ROLE'),'Parent selected identity leaked into worker');
    assert(!context.includes('PARENT_ONLY_BOT_IDENTITY'),'Bot identity leaked into worker');
    assert(!context.includes('ROOT_WORKER_FIXTURE'),'Parent transcript leaked into child');
    assert(body.tools.some(t=>t.function.name==='file_read'));
    assert(body.tools.some(t=>t.function.name==='file_patch'));
    if(stop) { await pause(10000); delta={content:'This must not settle successfully after cancellation.'}; }
    else if(results.length===0) delta=tool('file_read',{path:'input.txt'});
    else if(results.length===1) {
      assert(JSON.stringify(results[0]).includes('verified browser worker marker'));
      delta=tool('file_patch',{patch:`*** Begin Patch\n*** Add File: proof.txt\n${marker.split('\n').slice(0,-1).map(line=>'+'+line+'\n').join('')}*** End Patch`});
    } else if(results.length===2) delta=tool('file_read',{path:'proof.txt'});
    else if(results.length===3) {
      assert(JSON.stringify(results[2]).includes('verified browser worker marker'));
      assert(body.tools.some(t=>t.function.name==='command_run'));
      delta=tool('command_run',{command:"cmp -s input.txt proof.txt && printf 'worker command check passed\\n'",cwd:'.',timeout_seconds:10});
    } else {
      assert.equal(results.length,4);
      const output=results[3].content;
      const outcome=JSON.parse(output.split('\n')[0]);
      assert.equal(outcome.exit_code,0,'The worker must run a real successful check');
      assert.equal(outcome.cleanup_confirmed,true,'The command scope must settle');
      assert(output.includes('worker command check passed'));
      delta={content:'Worker verified the actual file.'};
    }
  } else if(results.length===0) {
    assert(context.includes('PARENT_ONLY_ROLE'),'Lead lost its own selected identity');
    if(users.some(m=>JSON.stringify(m.content).includes('BOT_WORKER_FIXTURE')))
      assert(context.includes('PARENT_ONLY_BOT_IDENTITY'),'Bot-created work lost its saved bot identity');
    assert(body.tools.some(t=>t.function.name==='subagent_start'));
    delta=tool('subagent_start',{agent_id:'fixture-worker',task:stop?'CHILD_ASSIGNMENT STOP_FIXTURE wait for cancellation':'CHILD_ASSIGNMENT read input.txt, write proof.txt, read it back, then run a command to check the result.'});
  } else {
    assert.equal(results.length,1);
    if(!stop) assert(JSON.stringify(results[0]).includes('Worker verified the actual file.'));
    delta={content:stop?'Lead observed worker cancellation.':'Lead accepted verified worker result.'};
  }
  await pause(500);
  if(res.destroyed) return;
  res.writeHead(200,{'Content-Type':'text/event-stream'});
  res.end(`data: ${JSON.stringify({choices:[{index:0,delta,finish_reason:null}]})}\n\ndata: ${JSON.stringify({choices:[{index:0,delta:{},finish_reason:finish}]})}\n\ndata: [DONE]\n\n`);
}
export async function run({page,ok,request,root,wait,hydrated}) {
  const project=join(root,'project'); await mkdir(project); await writeFile(join(project,'input.txt'),marker);
  let chat=await ok('/api/app/chat/create',{title:'Native worker fixture'});
  await ok('/api/projects/open',{target:{Create:{title:'Worker fixture project',path:project}},chat_id:chat});
  let bot=null;
  if(process.env.KANTO_WORKER_BOT==='1') {
    const config=await ok('/api/app/configuration/load');
    bot=await ok('/api/bots/create',{draft:{name:'Fixture lead',instructions:'PARENT_ONLY_BOT_IDENTITY',agent_id:config.default_runtime.agent_id,provider:'custom',model:'goal-fixture',thinking_variant:'Default'}});
  }
  const assignment=`ROOT_WORKER_FIXTURE ${bot?'BOT_WORKER_FIXTURE ':''}delegate the read, write and verification assignment.`;
  await page.reload(); await hydrated();
  await page.getByRole('tab',{name:'Projects',exact:true}).click();
  await page.getByRole('button',{name:'Worker fixture project',exact:true}).click();
  const projectPane=page.locator('[data-sidebar-panel="projects"] .sidebar-project-view');
  await projectPane.waitFor();
  const projectBounds=await projectPane.boundingBox();
  await writeFile(join(root,'project-viewport.json'),JSON.stringify({bounds:projectBounds,viewport:page.viewportSize()},null,2));
  assert(projectBounds.height > page.viewportSize().height/2,'The dedicated Projects tab must not retain the old two-project preview height cap');
  await page.locator(`[data-sidebar-panel="projects"] button[data-chat-id="${chat}"]`).first().click();
  if(bot) {
    await page.getByRole('tab',{name:'Bots',exact:true}).click();
    await page.getByRole('button',{name:'Open Fixture lead',exact:true}).click();
    await page.getByRole('button',{name:'Choose project',exact:true}).click();
    await page.getByRole('menuitemradio',{name:/Worker fixture project/}).click();
  }
  const composer=page.getByRole('textbox',{name:'Message Kanto Bot',exact:true});
  await composer.fill(assignment);
  await page.getByRole('button',{name:'Send message',exact:true}).click();
  await page.getByRole('button',{name:'Workers',exact:true}).click();
  const panel=page.locator('section[aria-label="Native workers"]');
  await panel.getByText('Worker · Fixture worker',{exact:true}).waitFor({timeout:30000});
  await page.screenshot({path:join(root,'workers-live.png'),fullPage:true});
  await page.getByText('Lead accepted verified worker result.',{exact:true}).waitFor({timeout:30000});
  await page.getByRole('button',{name:'Stop generating',exact:true}).waitFor({state:'detached'});
  assert.equal(await readFile(join(project,'proof.txt'),'utf8'),marker);
  if(bot) {
    chat=await ok('/api/bots/thread',{id:bot.id});
    assert(chat>0,'The submitted conversation must belong to the actual saved bot');
  }
  let tree=await ok('/api/agent/workers',{chat_id:chat});
  assert.equal(tree.workers.length,2); assert(tree.workers.every(w=>w.status==='completed'));
  const worker=tree.workers.find(w=>w.parent_run_id);
  assert.notEqual(worker.chat_id,chat);
  assert.equal(worker.bot_id,null,'Worker must not become the calling bot');
  assert.equal(tree.workers.find(w=>!w.parent_run_id).bot_id,bot?.id??null);
  await panel.getByRole('textbox',{name:'Search workers'}).fill('no such worker');
  await wait(150); assert.equal(await panel.locator('article').count(),0);
  await panel.getByRole('textbox',{name:'Search workers'}).fill('');
  await composer.fill('Retain this unsent parent draft');
  const row=panel.locator('article').filter({has:page.getByText('Worker · Fixture worker',{exact:true})});
  await row.getByRole('button',{name:'Open conversation'}).click();
  await panel.getByText('Current draft kept. Finish or clear it before opening another conversation.',{exact:true}).waitFor();
  assert.equal(await composer.inputValue(),'Retain this unsent parent draft');
  await composer.fill(''); // Explicit fixture action, never an application-side discard.
  await row.getByRole('button',{name:'Open conversation'}).click();
  await page.getByText('Worker verified the actual file.',{exact:true}).waitFor();
  assert.equal(await panel.getByText('Current draft kept. Finish or clear it before opening another conversation.',{exact:true}).count(),0);
  assert.equal(await page.locator('.chat-message-column').getByText(assignment,{exact:true}).count(),0);
  await page.screenshot({path:join(root,'worker-conversation.png'),fullPage:true});
  await panel.locator('article').filter({has:page.locator('strong').filter({hasText:/^Lead ·/})}).getByRole('button',{name:'Open conversation'}).click();
  await page.getByText('Lead accepted verified worker result.',{exact:true}).waitFor();
  await composer.fill('STOP_FIXTURE delegate a worker that waits for cancellation.');
  await page.getByRole('button',{name:'Send message',exact:true}).click();
  await panel.getByRole('button',{name:'Refresh',exact:true}).click();
  const stopping=panel.locator('article').filter({has:page.getByText('Worker · Fixture worker',{exact:true})});
  await stopping.getByRole('button',{name:'Stop subtree',exact:true}).waitFor({timeout:30000});
  await page.getByRole('button',{name:'Close workers',exact:true}).click();
  await wait(200);
  const detached=await ok('/api/agent/workers',{chat_id:chat});
  assert.equal(detached.workers.find(w=>w.parent_run_id).status,'running','Closing a view must not stop execution');
  await page.getByRole('button',{name:'Workers',exact:true}).click();
  await stopping.getByRole('button',{name:'Stop subtree',exact:true}).click();
  await page.getByText('Lead observed worker cancellation.',{exact:true}).waitFor({timeout:30000});
  await panel.getByRole('status').filter({hasText:'Stop requested. Worker status below reflects durable state.'}).waitFor();
  await page.getByRole('button',{name:'Stop generating',exact:true}).waitFor({state:'detached'});
  tree=await ok('/api/agent/workers',{chat_id:chat});
  await writeFile(join(root,'workers-observed.json'),JSON.stringify({requests,tree,project,chat,botId:bot?.id??null},null,2));
  assert.equal(tree.workers.find(w=>w.parent_run_id).status,'cancelled');
  assert.equal(tree.workers.find(w=>w.parent_run_id).bot_id,null);
  if(bot) {
    const replacement=await ok('/api/bots/create',{draft:{name:'Replacement identity',agent_id:bot.agent_id,provider:'custom',model:'goal-fixture'}});
    const callsBefore=requests.length;
    const denied=await request('/api/v2/agent/run/start',{request:{chat_id:chat,bot_id:replacement.id,access_scope:'workspace_write',prompt:'Identity-rebinding rejection probe',agent_id:bot.agent_id,preferred_provider_id:'custom',preferred_model_id:'goal-fixture',preferred_account_id:'goal-fixture-account'}});
    await writeFile(join(root,'bot-rebind-denial.json'),JSON.stringify(denied,null,2));
    assert.notEqual(denied.status,200);
    assert(JSON.stringify(denied.value).includes("cannot change a thread's bot identity"),'Reject for actual identity binding, not missing authentication/model');
    assert.equal(await ok('/api/bots/thread',{id:bot.id}),chat);
    assert.equal(await ok('/api/bots/thread',{id:replacement.id}),null);
    assert.deepEqual(await ok('/api/agent/workers',{chat_id:chat}),tree,'Rejected rebinding must not start another run');
    assert.equal(requests.length,callsBefore,'Rejected rebinding must not call inference');
  }
  assert.equal(tree.workers.find(w=>!w.parent_run_id).bot_id,bot?.id??null,'Thread-derived bot identity must remain in frozen run provenance');
  assert.equal(requests.length,10,'One five-turn child with a command check, two parent turns, then one cancelled child and two parent turns');
  await page.screenshot({path:join(root,'worker-cancelled.png'),fullPage:true});
  await writeFile(join(root,'workers.json'),JSON.stringify({requests,tree,project,chat,botId:bot?.id??null},null,2));
}
