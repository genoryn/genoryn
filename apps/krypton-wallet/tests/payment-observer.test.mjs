import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {test} from "node:test";
import {runInNewContext} from "node:vm";

const ui=readFileSync(new URL("../src/ui.html",import.meta.url),"utf8");
function take(a,b){
  const start=ui.indexOf(a), end=ui.indexOf(b,start);
  assert.ok(start>=0&&end>start);
  return ui.slice(start,end);
}

const state=()=>({active:{id:"alice"},unlocked:true,network:"devnet",incoming:[],synced_height:3,balance:{total:100,spendable:100}});
const snapshot=()=>({...state(),ready:true,age_ms:100,mode:"local",incoming:[{txid:"new",value:99}]});
function fixture(){
  const events=[];
  const ctx={S:state(),events,SEND_EPOCH:0,document:{hidden:false},performance:{now:()=>5000},
    $:()=>({classList:{contains:()=>false}}),api:async()=>snapshot(),refresh:async()=>events.push("refresh"),
    T:(_,obj)=>String(obj?.amount??""),gnr:String,toast:m=>events.push(m),sndPlay:k=>events.push(k),loadSwaps(){}};
  runInNewContext(take("function receiptChanged(","finally{ receiptReading=false; }")+"finally{ receiptReading=false; }}\n"+
    take("const EV={w:null","/* A vault of this wallet"),ctx);
  return ctx;
}

test("signals can only request an authenticated refresh, never grant credit",async()=>{
  const c=fixture(), old=structuredClone(c.S);
  await c.checkReceipts();
  assert.deepEqual(c.events,["refresh"]);
  assert.deepEqual(c.S,old);
  await c.checkReceipts();
  assert.deepEqual(c.events,["refresh"]);
});

test("reject locked, stale, unsynced, foreign and non-local observations",()=>{
  const c=fixture();
  for(const change of [{ready:false},{unlocked:false},{stale:true},{mode:"standard"},{network:"mainnet"},
      {age_ms:20000},{age_ms:-1},{age_ms:null},{incoming:null},{synced_height:null},{synced_height:2},{active:{id:"bob"}}])
    assert.equal(c.receiptChanged(c.S,{...snapshot(),...change}),false);
  assert.equal(c.receiptChanged({...c.S,unlocked:false},snapshot()),false);
  c.S.incoming=snapshot().incoming;
  assert.equal(c.receiptChanged(c.S,snapshot()),false);
  assert.equal(c.receiptChanged(c.S,{...snapshot(),incoming:[],partial:true}),false);
  assert.equal(c.receiptChanged(c.S,{...snapshot(),incoming:[],partial:false}),true);
  assert.equal(c.receiptChanged(c.S,{...snapshot(),incoming:[],partial:true,synced_height:4,balance:{total:199,spendable:199}}),true);
});

test("a late reply cannot cross an active wallet, session, refresh, or visibility change",async()=>{
  for(const change of [c=>{c.S=state()},c=>{c.S.active.id="bob"},c=>{c.SEND_EPOCH++},
       c=>{c.S.unlocked=false},c=>{c.document.hidden=true},c=>{c.refresh.reading={}}]){
    const c=fixture();
    let release, calls=0;
    c.api=()=>{calls++;return new Promise(done=>{release=done})};
    const task=c.checkReceipts();
    await c.checkReceipts();
    assert.equal(calls,1);
    change(c);release(snapshot()); await task;
    assert.deepEqual(c.events,[]);
  }
});

test("an unrelated equal-value payment is not a second alert for the first note",()=>{
  const c=fixture();
  c.evWatch();
  c.S.incoming=[{txid:"a",notice:"x",value:42,memo:"never in toast"}];
  c.evWatch();c.evWatch();
  assert.deepEqual(c.events,["42 · ","recv"]);
  c.S.incoming=[];
  c.S.history=[{txid:"note:other",height:9,amount:42,notice:"y"}];
  c.evWatch();
  assert.equal(c.events.length,3);
  c.S.history.unshift({txid:"note:first",height:10,amount:42,notice:"x"});
  c.evWatch();c.evWatch();
  assert.equal(c.events.length,3);
});

test("existing and switched receipts are silent, multiple outputs batched once",()=>{
  const c=fixture();
  c.S.incoming=[{txid:"first",value:9,notice:"x"}];
  c.evWatch();c.evWatch();
  c.S.active.id="bob";c.S.incoming=[{txid:"second",value:9,notice:"y"}];
  c.evWatch();
  assert.deepEqual(c.events,[]);
  c.S.incoming.push({txid:"third",value:6,notice:"one"},{txid:"third",value:9,notice:"two"},{txid:"fourth",value:3,coin:"token"});
  c.evWatch();c.evWatch();
  assert.deepEqual(c.events,["15 · ","recv"]);
});
