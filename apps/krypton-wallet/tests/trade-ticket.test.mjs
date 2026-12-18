import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const html=readFileSync(new URL('../src/ui.html',import.meta.url),'utf8');
const start=html.indexOf('function mkTicketMode(');
const dock=html.slice(start,html.indexOf("$('mkMore').addEventListener",start));

function ticket(){
  const events=[], nodes=new Map();
  function $(id){
    if(!nodes.has(id))nodes.set(id,{
      id, moves:0, classList:{toggle(){}},
      setAttribute(key,value){this[key]=value;},
      focus(){events.push(id);},scrollIntoView(){events.push(id);},
      append(...list){for(const n of list){n.moves++;n.parentElement=this;}},
      prepend(n){this.append(n);},after(n){this.parentElement.append(n);}
    });
    return nodes.get(id);
  }
  $('bdFormHome').append($('bdForm'));
  $('tab-swap').append($('qsHome'),$('qsOrdersBox'));
  $('qsHome').append($('qsCard'));
  const ctx={$,mkHistory(){},bdBalSet(quiet){assert.equal(quiet,true);},bdPer(){}};
  // The ticket has no API, signing or publication capability of its own.
  runInNewContext(dock,ctx);
  return {...ctx,events};
}

test('Trade uses a single offer form across Exchange and Publish without losing a draft',()=>{
  for(const id of ['bdForm','bdGnr','bdBtc','bdSide','bdDur','bdPubBtn','qsCard','qsOrdersBox']){
    assert.equal(html.split('id="'+id+'"').length,2,id);
  }
  const {$,mkDock,mkTicketMode}=ticket();
  mkDock('market');
  assert.equal($('bdForm').parentElement.id,'mkOffer');
  assert.equal($('mkOfferMode')['aria-pressed'],'true');
  assert.equal($('mkQuick').hidden,true);
  $('bdGnr').value='12.34567891';
  $('bdDur').value='72';
  const moves=$('bdForm').moves;
  mkTicketMode(true);
  mkDock('market');
  assert.equal($('bdForm').moves,moves);
  assert.equal($('mkQuickMode')['aria-pressed'],'true');
  assert.equal($('mkOffer').hidden,true);
  mkDock('swap');
  assert.equal($('qsCard').parentElement.id,'qsHome');
  assert.equal($('qsOrdersBox').parentElement.id,'tab-swap');
  mkDock('publish');
  assert.equal($('bdForm').parentElement.id,'bdFormHome');
  mkDock('market');
  assert.equal($('qsCard').parentElement.id,'mkQuick');
  assert.equal($('qsOrdersBox').parentElement.id,'mkQuick');
  assert.equal($('bdForm').parentElement.id,'mkOffer');
  assert.equal($('mkOffer').hidden,false);
  assert.equal($('bdGnr').value,'12.34567891');
  assert.equal($('bdDur').value,'72');
});

test('Publish shortcuts stay on Exchange and focus the editable amount even for a floating buy',()=>{
  const {$,events,mkDock,mkOpenPublish,mkTicketMode}=ticket();
  mkDock('market');
  for(const disabled of [false,true]){
    mkTicketMode(true);
    $('bdGnr').disabled=disabled;
    $('mkOffer').scrollTop=220;
    mkOpenPublish();
    assert.equal($('mkOffer').hidden,false);
    assert.equal($('mkQuick').hidden,true);
    assert.equal($('mkOffer').scrollTop,0);
    assert.deepEqual(events.splice(0),['mkTicket',disabled?'bdBtc':'bdGnr']);
  }
});

// Exercise the real Max handlers with controlled wallet replies. Only three
// read-only endpoints are available to this harness.
function snippet(first, after) {
  const from=html.indexOf(first), to=html.indexOf(after,from+first.length);
  assert.ok(from>=0 && to>from,first);
  return html.slice(from,to);
}

const maxCode=[
  snippet('let bdMaxPending=', 'function bdBalSet('),
  snippet('const btcIn=', '\n'),
  snippet('const btcChg=', "/* The wallet's own Bitcoin addresses"),
  snippet('function btcMax(', 'async function swBtcMax(')
].join('\n');

function deferred() {
  let resolve, reject;
  const promise=new Promise((ok,fail)=>{resolve=ok;reject=fail;});
  return {promise,resolve,reject};
}

function maxTicket(side='sell_gnr') {
  const S={active:{id:'a'},owner:'owner-a',network:'mainnet',unlocked:true,working:false};
  const wallet={...S,active:{...S.active},market_available:2_500_010_241};
  const bitcoin={owner:S.owner,network:'main',confirmed:200001,pending:9000,change:2000,
    total:209001,committed:41000,pay_fee:2900,offer_reserve:3100};
  const nodes=new Map([['bdForm',new EventTarget()]]);
  const $=id=>{
    if(!nodes.has(id))nodes.set(id,{value:'',hidden:false});
    return nodes.get(id);
  };
  $('bdGnr').value='100';
  $('bdBtc').value='0.0003';
  const calls=[];
  const replies={
    '/api/send-plan?max=1&fee=2560':()=>({max:9_000_007_681}),
    '/api/state':()=>wallet,
    '/api/btc':()=>bitcoin
  };
  const noop=()=>{};
  const ctx={
    $, S, QS:{bal:null,balAt:0}, bdSide:side, CUR:'market', SEND_EPOCH:1,
    api:async path=>{calls.push(path);return replies[path]();},
    bdMkt:()=>({}),bdFol:()=>false,bdFolFill:noop,bdPer:noop,bdBalSet:noop,
    renderTradeBars:noop,btcProgress:noop,btcAddrs:noop,btcSum:noop,
    tabOn:t=>t===ctx.CUR,btcUsd:()=>0,btcFmt:String,toast:noop,T:s=>s
  };
  runInNewContext(maxCode,ctx);
  return {ctx,$,calls,replies,wallet,bitcoin};
}

test('Sell Max never overwrites new drafts, including a round trip between sides',async()=>{
  for(const change of ['side','wallet','owner','epoch','lock','busy','pane','tab','edit','round trip']){
    const {ctx,$,replies,calls}=maxTicket();
    const plan=deferred();
    replies['/api/send-plan?max=1&fee=2560']=()=>plan.promise;
    const pending=ctx.bdMaxFill();
    await ctx.bdMaxFill(); // A double click must not race two requests.
    assert.deepEqual(calls,['/api/send-plan?max=1&fee=2560']);
    switch(change){
      case 'side': ctx.bdSide='buy_gnr';break;
      case 'wallet': ctx.S.active.id='b';break;
      case 'owner': ctx.S.owner='owner-b';break;
      case 'epoch': ctx.SEND_EPOCH++;break;
      case 'lock': ctx.S.unlocked=false;break;
      case 'busy': ctx.S.working=true;break;
      case 'pane': $('mkOffer').hidden=true;break;
      case 'tab': ctx.CUR='wallet';break;
      case 'edit': $('bdGnr').value='23.45';break;
      case 'round trip':
        ctx.bdSide='buy_gnr';
        $('bdForm').dispatchEvent(new Event('click'));
        ctx.bdSide='sell_gnr';
    }
    plan.resolve({max:8_000_007_680});
    await pending;
    assert.equal($('bdGnr').value,change==='edit'?'23.45':'100',change);
    assert.equal($('bdBtc').value,'0.0003',change);
    assert.equal(calls.length,1,change);
  }
});

test('Sell Max rechecks the form after the second read and permits a fresh retry',async()=>{
  const {ctx,$,replies,wallet}=maxTicket();
  const started=deferred(), latest=deferred();
  replies['/api/state']=()=>{started.resolve();return latest.promise;};
  const pending=ctx.bdMaxFill();
  await started.promise;
  $('bdBtc').value='0.009';
  latest.resolve(wallet);
  await pending;
  assert.equal($('bdGnr').value,'100');
  assert.equal($('bdBtc').value,'0.009');
  await ctx.bdMaxFill();
  assert.equal($('bdGnr').value,'25.00000001');
});

test('Sell Max respects both legacy commitments and note-merge fees down to one atom',async()=>{
  for(const [tab,plan,available,expected] of [
    ['market',9_000_007_681,2_500_010_241,'25.00000001'],
    ['publish',1_300_007_681,2_500_010_241,'13.00000001'],
    ['market',9_000_007_681,10_240,'100'],
    ['market',9_000_007_681,null,'100']
  ]){
    const {ctx,$,replies,wallet,calls}=maxTicket();
    ctx.CUR=tab;
    wallet.market_available=available;
    replies['/api/send-plan?max=1&fee=2560']=()=>({max:plan});
    await ctx.bdMaxFill();
    assert.deepEqual(calls,['/api/send-plan?max=1&fee=2560','/api/state']);
    assert.equal($('bdGnr').value,expected);
  }
  const {ctx,$,wallet}=maxTicket();
  wallet.owner='owner-b';
  await ctx.bdMaxFill();
  assert.equal($('bdGnr').value,'100');
});

test('Only a matching Devnet or Testnet wallet may use its native plan without market_available',async()=>{
  for(const network of ['devnet','testnet']){
    for(const mismatch of ['none','network','owner','locked','failed']){
      const {ctx,$,wallet,replies}=maxTicket();
      ctx.S.network=wallet.network=network;
      wallet.market_available=null;
      if(mismatch==='network')wallet.network='mainnet';
      if(mismatch==='owner')wallet.owner='owner-b';
      if(mismatch==='locked')wallet.unlocked=false;
      if(mismatch==='failed')replies['/api/state']=()=>Promise.reject(Error('offline'));
      await ctx.bdMaxFill();
      assert.equal($('bdGnr').value,mismatch==='none'?'90.00000001':'100',network+' '+mismatch);
    }
  }
});

test('Buy Max refreshes BTC, counts only own change and deducts commitments and fees',async()=>{
  const {ctx,$,bitcoin,calls}=maxTicket('buy_gnr');
  ctx.QS.bal={...bitcoin,confirmed:999999};
  ctx.QS.balAt=Date.now();
  await ctx.bdMaxFill();
  assert.deepEqual(calls,['/api/btc']);
  // 200001 + 2000 - 41000 - 2900 - 3100 - 200 sat.
  assert.equal($('bdBtc').value,'0.00154801');
  assert.equal($('bdGnr').value,'100');
});

test('Failed and wrong-owner BTC lookups invalidate the cache without filling Max',async()=>{
  for(const reply of [()=>Promise.reject(Error('offline')),()=>({owner:'owner-b',confirmed:999999})]){
    const {ctx,$,bitcoin,replies}=maxTicket('buy_gnr');
    ctx.QS.bal=bitcoin;
    replies['/api/btc']=reply;
    await ctx.bdMaxFill();
    assert.equal(ctx.QS.bal,null);
    assert.equal($('bdBtc').value,'0.0003');
  }
});

test('A delayed BTC reply cannot overwrite a newer balance or a different wallet',async()=>{
  for(const switched of [false,true]){
    const {ctx,$,bitcoin,replies}=maxTicket('buy_gnr');
    const old=deferred();
    replies['/api/btc']=()=>old.promise;
    const pending=ctx.bdMaxFill();
    if(switched){
      ctx.S.active.id='b';
      ctx.S.owner='owner-b';
      ctx.SEND_EPOCH++;
    }
    const latest={...bitcoin,owner:ctx.S.owner,confirmed:12345};
    replies['/api/btc']=()=>latest;
    await ctx.btcLoad(true);
    old.resolve(bitcoin);
    await pending;
    assert.equal(ctx.QS.bal,latest);
    assert.equal($('bdBtc').value,'0.0003');
  }
});

test('A BTC reply arriving after lock, wallet switch or draft edit never fills Buy Max',async()=>{
  for(const change of ['lock','switch','edit']){
    const {ctx,$,bitcoin,replies}=maxTicket('buy_gnr');
    const old=deferred();
    replies['/api/btc']=()=>old.promise;
    const pending=ctx.bdMaxFill();
    if(change==='lock')ctx.S.unlocked=false;
    if(change==='switch')ctx.S.active.id='b';
    if(change==='edit')$('bdBtc').value='0.12345678';
    old.resolve(bitcoin);
    await pending;
    assert.equal($('bdBtc').value,change==='edit'?'0.12345678':'0.0003');
    if(change!=='edit')assert.equal(ctx.QS.bal,null);
  }
});
