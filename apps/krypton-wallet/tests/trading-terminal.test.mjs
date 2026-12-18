// Offline fixtures only. Never open a wallet or send an order.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { runInNewContext } from 'node:vm';
import { readFileSync } from 'node:fs';

const src = readFileSync(new URL('../src/ui.html', import.meta.url), 'utf8');
function fragment(a, b) {
  const start = src.indexOf(a), end = src.indexOf(b, start);
  assert.ok(start > 0 && end > start);
  return src.slice(start, end);
}
const pure = {};
runInNewContext(fragment('function mkCandles(', 'const TAPE=') +
                fragment('function matchAtoms(', 'let matchBusy='), pure);

test('candles aggregate settled swaps, preserve gaps and ignore duplicates', () => {
  function trade(at, id, sats) {
    return { at, hash: id.repeat(64), verified: true, claim: {}, gnr: 1e8, sats };
  }
  const rows = [trade(10801,'c',42), trade(3610,'b',47), trade(3610,'a',40),
    trade(3601,'e',45), trade(3601,'e',45), trade(50000,'f',1),
    { ...trade(5000,'d',999), verified: false }, { ...trade(5500,'0',500), claim: null }];
  const candles = pure.mkCandles(rows,3600,10810);
  assert.equal(candles.length,2);
  assert.deepEqual({...candles[0]}, { t:3600, o:45, h:47, l:40, n:3, volume:3, c:47 });
  assert.equal(candles[1].t,10800);
  assert.equal(pure.mkCandles(rows,86400,10810).length,1);
  assert.equal(pure.mkCandles(rows,200,10810).length,0);
});
test('quote matching uses integer satoshis and only fully covered, unpaused prices', () => {
  const {matchAtoms,matchOffer} = pure, g=matchAtoms('17.00000001');
  assert.equal(g,1700000001);
  for(const bad of ['-1','1e3','0.000000001','0.00000000','NaN','90071992.54740992'])
    assert.equal(matchAtoms(bad),0);
  const bid = {id:'1'.repeat(32),gnr:g,short:false,fee:500,sats:1000001,far:false};
  const quote = {buying:false,paused:false,options:[bid]};
  assert.equal(matchOffer(quote,false,g,1000001,0),bid);
  assert.equal(matchOffer(quote,false,g,1000002,0),undefined);
  assert.equal(matchOffer({...quote,paused:true},false,g,1000001,0),undefined);
  for(const change of [{short:true},{far:true},{gnr:g-1},{fee:1000001},{id:'short'}])
    assert.equal(matchOffer({...quote,options:[{...bid,...change}]},false,g,1000001,0),undefined);
  const q = {...quote,buying:true,options:[{...bid,sats:1002502}]};
  assert.equal(matchOffer(q,true,g,1000001,25),undefined);
  q.options[0].sats--;
  assert.equal(matchOffer(q,true,g,1000001,25),q.options[0]);
  assert.equal(matchOffer(q,true,g,1000001,26),undefined);
  assert.equal(matchOffer(q,false,g,1000001,25),undefined);
});
test('external drafts can only prefill a local review for an unlocked mainnet wallet', () => {
  const calls = [], values = { qsAmt: {focus(){}}, bdFindIn:{} };
  const ctx = { window:{}, S:{active:{id:'demo'},network:'mainnet',unlocked:true}, modalDone:null,
    QS:{busy:false},matchBusy:false,document:{querySelector:()=>({click(){}})},
    goTab:t=>calls.push(t), bdFind:id=>calls.push(id), qsUnit:u=>calls.push(u), $:id=>values[id] };
  runInNewContext(fragment('function mkDraftAllowed(', 'function matchAtoms('), ctx);
  const {reviewQuickDraft,reviewMarketOffer}=ctx.window;
  const id='ab'.repeat(16);
  assert.equal(reviewMarketOffer(id+'?execute=true'),false);
  assert.equal(reviewQuickDraft('buy',0),false);
  assert.equal(reviewQuickDraft('buy',1.5),false);
  assert.equal(reviewQuickDraft('sell',2100000000000001),false);
  assert.equal(reviewQuickDraft('publish',10000),false);
  ctx.S.network='devnet';
  assert.equal(reviewMarketOffer(id),false);
  ctx.S.network='mainnet'; ctx.S.unlocked=false;
  assert.equal(reviewQuickDraft('buy',10000),false);
  ctx.S.unlocked=true;ctx.modalDone=()=>{};
  assert.equal(reviewQuickDraft('buy',10000),false);
  ctx.modalDone=null;
  assert.deepEqual(calls,[]);
  assert.equal(reviewQuickDraft('buy',123456789),true);
  assert.equal(values.qsAmt.value,'1.23456789');
  assert.equal(reviewMarketOffer(id),true);
  assert.deepEqual(calls,['swap','gnr','market',id]);
});

test('only first-party full offer links or manual codes can open an offer', () => {
  const ctx={};
  runInNewContext(fragment('const offerCode=', 'function bdCodeBtn(')+'this.lookup=offerHex;',ctx);
  const id='a1b2'.repeat(8), code='GNR-A1B2-A1B2-A1B2';
  assert.equal(ctx.lookup(code),id.slice(0,12));
  for(const base of ['genoryn.exchange/', 'genoryn.trade/', 'genoryn.io/exchange']) {
    const link='https://'+base+'#offer='+id;
    assert.equal(ctx.lookup(link),id);
    assert.equal(ctx.lookup(code+'  '+link),id);
    assert.equal(ctx.lookup('GNR-0000-A1B2-A1B2 '+link),null);
    assert.equal(ctx.lookup(link+'&buy=true'),null);
    assert.equal(ctx.lookup(link.replace('https://','http://')),null);
  }
  assert.equal(ctx.lookup('https://genoryn.io.bad.test/#offer='+id),null);
});
