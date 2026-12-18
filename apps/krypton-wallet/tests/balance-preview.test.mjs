// Exercise the real, ephemeral browser request. Only synthetic balances are used.
import {webcrypto} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import assert from 'node:assert/strict';
import test from 'node:test';

const read=name=>readFileSync(new URL(name,import.meta.url),'utf8');
const ui=read('../src/ui.html');
const part=(start,end)=>ui.slice(ui.indexOf(start),ui.indexOf(end,ui.indexOf(start)));
const code=part('let viewJob=null;', '// A public handoff')+part('function mkAtomsText(', 'window.reviewQuickDraft=');
function setup(host){
  const elements={};
  const ctx={location:{origin:'https://'+host},crypto:webcrypto,TextEncoder,TextDecoder,btoa,atob,
    adding:false,modalDone:null,CUR:'market',setTimeout,clearTimeout,T:String,TE:String,esc:String,
    S:{active:{id:'test'},owner:'demo',network:'mainnet',exists:true,unlocked:true,market_available:150000001},
    btc:{owner:'demo',network:'main',confirmed:1200000,committed:200000,pending:850},
    $:id=>elements[id]??=(id==='viewConsent'?{checked:true}:{}), calls:[],messages:[],errors:[],copies:[],
    ask:async opt=>{
      ctx.messages.push(opt);
      if(opt.input)return ctx.text;
      await new Promise(resolve=>setImmediate(resolve));
      if(ctx.onReview)ctx.onReview();
      return true;
    },
    api:async(...args)=>{
      ctx.calls.push(args);
      if(args[0]==='/api/state')return ctx.S;
      if(args[0]==='/api/btc'&&ctx.btc)return ctx.btc;
      throw Error();
    },
    clipHolds:async s=>{ctx.copies.push(s);return true;},toast:(txt,bad)=>{if(bad)ctx.errors.push(txt);}
  };
  ctx.window=ctx;
  runInNewContext(read('../../../design/assets/balance-view.js')+code,ctx);
  return ctx;
}

for(const host of ['genoryn.trade','genoryn.exchange']){
  test('local consent and encrypted desktop round trip on '+host,async()=>{
    const ctx=setup(host);
    if(host==='genoryn.trade')ctx.btc=null;
    const request=await ctx.GNRView.begin();
    ctx.text=request.text;
    await ctx.marketPreview();
    assert.equal(ctx.errors.length,0);
    assert.ok(ctx.messages[1].body.includes(host)&&ctx.messages[1].body.includes(request.code));
    assert.ok(ctx.messages[1].body.includes('1.50000001'));
    assert.equal(ctx.messages[1].body.includes('0.01000000'),!!ctx.btc);
    assert.equal(ctx.copies.length,1);
    const snapshot=await request.read(ctx.copies[0]);
    assert.equal(snapshot.source,'desktop');
    assert.equal(snapshot.gnr,150000001);
    assert.equal(snapshot.btc,ctx.btc?1000000:null);
    assert.deepEqual(ctx.calls,[['/api/btc'],['/api/state'],['/api/btc'],['/api/state']]);
    await assert.rejects(request.read(ctx.copies[0]));
  });
}

test('a request alone, a lock, a wallet change or a new amount never copies a reply',async()=>{
  const request=await setup('genoryn.exchange').GNRView.begin();
  for(const change of [
    c=>{c.$('viewConsent').checked=false;}, c=>{c.S.unlocked=false;},
    c=>{c.S.active.id='other';}, c=>{c.S.owner='other';}, c=>{c.S.network='devnet';},
    c=>{c.btc.owner='other';}, c=>{c.S.market_available++;}, c=>{c.btc.committed++;},
    c=>{c.S.market_available=null;}, c=>{c.CUR='wallet';}
  ]){
    const ctx=setup('genoryn.exchange');ctx.text=request.text;ctx.onReview=()=>change(ctx);
    await ctx.marketPreview();
    assert.equal(ctx.messages.length,2);
    assert.equal(ctx.copies.length,0);
  }
  request.cancel();
});

test('invalid request or locked wallet cannot trigger a balance lookup',async()=>{
  const ctx=setup('genoryn.trade');ctx.text='invalid';
  await ctx.marketPreview();
  ctx.S.unlocked=false;
  await ctx.marketPreview();
  assert.equal(ctx.messages.length,1);assert.equal(ctx.calls.length,0);assert.equal(ctx.copies.length,0);
});
