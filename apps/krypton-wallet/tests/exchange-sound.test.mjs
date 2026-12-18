import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';

const html = readFileSync(new URL('../src/ui.html',import.meta.url),'utf8');
function part(a,b) {
  const start=html.indexOf(a),end=html.indexOf(b,start);
  assert.ok(end>start && start>=0);
  return html.slice(start,end);
}
function wallet(settings={}) {
  const storage=new Map([['gk-sound',JSON.stringify(settings)]]);
  const events=[];
  const ctx=vm.createContext({localStorage:{getItem:k=>storage.get(k),setItem:(k,v)=>storage.set(k,v)},
    document:{hidden:false}, CUR:'market', sndTones:name=>events.push(name), events});
  vm.runInContext(part('const SND=','function sndCtx')+part('function sndPlay(kind)','/* The opening sound')+
    part('const exchangeAlerts=','async function refreshBoard'),ctx);
  return ctx;
}
const live=(id,extra={})=>({id,online:true,expires_in:100,...extra});
const book=(...offers)=>({board:'g',offers_loaded:true,offers});

test('initial snapshot, offline rows, reconnection, expired offers and account changes stay quiet',()=>{
  const w=wallet();
  w.observeListings('A',book(live('old')),1000);
  w.observeListings('A',book(live('expired',{expires_in:0}),live('offline',{online:false}),live('pending',{pending:true})),1500);
  w.observeListings('A',book(live('offline')),2000);
  w.observeListings('B',book(live('other')),3000);
  w.observeListings('B',book(live('later')),34000);
  assert.deepEqual(w.events,[]);
  w.observeListings('B',book(live('new')),35000);
  w.observeListings('B',book(live('new'),live('burst')),35500);
  w.observeListings('B',book(live('ours',{mine:true})),36000);
  assert.deepEqual(w.events,['offer','listed']);
});
test('Exchange mute and old swap opt-out silence all four exchange sounds only',()=>{
  for (const cats of [{exchange:false},{swap:false}]) {
    const w=wallet({cats});
    for(const k of ['offer','listed','sale','swap']) assert.equal(w.sndPlay(k),false);
    assert.equal(w.sndPlay('recv'),true);
    assert.deepEqual(w.events,['recv']);
  }
});
test('background and global mute apply to both buys and sells',()=>{
  const w=wallet();
  w.document.hidden=true;
  assert.equal(w.sndPlay('sale'),false);
  w.document.hidden=false;
  assert.equal(w.sndPlay('sale'),true);
  assert.equal(w.sndPlay('swap'),true);
  assert.deepEqual(w.events,['sale','swap']);
  assert.equal(wallet({on:false}).sndPlay('sale'),false);
});
