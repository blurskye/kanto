// Test-only loopback model and owned-project setup for native package validation.
// Copied beside web-workers-scenario.mjs before the application source is hidden.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {networkInterfaces} from 'node:os';
import {mkdtemp,readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {infer,requests} from './web-workers-scenario.mjs';
const [root,fixture,mode='direct']=process.argv.slice(2);
assert(['direct','bot'].includes(mode));
assert(root.startsWith('/tmp/kanto-linux-gallery-'));
assert.deepEqual(Object.keys(networkInterfaces()),['lo']);
const model=JSON.parse(await readFile(join(fixture,'fixture-model.json'),'utf8'));
assert(model.paidInference===false && Number.isInteger(model.port) && model.port>0 && model.port<65536);
const errors=[];
const server=createServer(async(req,res)=>{
  try {
    assert.equal(req.headers.authorization,'Bearer fixture-only');
    if(req.url==='/models') {
      res.writeHead(200,{'Content-Type':'application/json'});
      return res.end(JSON.stringify({data:[{id:'goal-fixture',limit:{context:100000,output:1000},modalities:{input:['text'],output:['text']},reasoning:false}]}));
    }
    assert.equal(req.url,'/infer');
    let raw='';
    for await(const part of req) { raw+=part; assert(raw.length<4*1024*1024); }
    const body=JSON.parse(raw);
    assert.equal(body.model,'goal-fixture'); assert.equal(body.stream,true);
    await infer(body,res);
  } catch(error) {
    errors.push(String(error));
    if(!res.headersSent) res.writeHead(500);
    res.end('Owned model fixture failed; inspect native-model.json.');
  } finally {
    await writeFile(join(root,'native-model.json'),JSON.stringify({requests,errors,paidInference:false},null,2));
  }
});
await new Promise(resolve=>server.listen(model.port,'127.0.0.1',resolve));
const origin='http://localhost:8192';
let cookie='',binding;
async function api(path,body,bound=true) {
  const headers={'Content-Type':'application/json',Origin:origin};
  if(cookie) headers.Cookie=cookie;
  if(bound) {
    headers['x-kanto-runtime']=binding.runtime_id;
    headers['x-kanto-principal']=binding.principal_id;
    headers['x-kanto-session']=binding.session_id;
  }
  const response=await fetch(origin+path,{method:'POST',headers,body:JSON.stringify(body)});
  assert.equal(response.status,200,`${path}: ${await response.clone().text()}`);
  const cookies=response.headers.getSetCookie();
  if(cookies.length) cookie=cookies.map(value=>value.split(';')[0]).join('; ');
  return response.json();
}
await api('/api/auth/login',{username:'goal-fixture',password:'disposable fixture password'},false);
binding=(await api('/api/auth/status',{},false)).binding;
assert(binding);
const project=await mkdtemp('/tmp/kanto-native-project-');
await writeFile(join(project,'input.txt'),'verified browser worker marker\n');
const chat=await api('/api/app/chat/create',{title:'Native live worker'});
await api('/api/projects/open',{target:{Create:{title:'Native execution fixture',path:project}},chat_id:chat});
let botId=null;
if(mode==='bot') {
  const config=await api('/api/app/configuration/load',{});
  const bot=await api('/api/bots/create',{draft:{name:'Native fixture lead',instructions:'PARENT_ONLY_BOT_IDENTITY',agent_id:config.default_runtime.agent_id,provider:'custom',model:'goal-fixture',thinking_variant:'Default'}});
  botId=bot.id;
}
await writeFile(join(root,'native-model-ready.json'),JSON.stringify({project,chat,botId,port:model.port,paidInference:false}));
console.log('Native loopback worker fixture ready.');
