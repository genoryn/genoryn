import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
const dir = new URL("../../website/assets/", import.meta.url);
const load = (name) => import("data:text/javascript;base64,"+readFileSync(new URL(name,dir)).toString("base64"));
const {book,preview,candles,decimal}=await load("terminal-math.js");
const fixture=(i,sats=30000,side="sell_gnr")=>({id:String(i).padStart(32,"0"),listed:50,expires:500,online:true,gnr:1e10,min:1e8,sats,side});
const sample = {now:100, pending:[], trades:[],offers:[fixture(1),fixture(2,29000),{...fixture(3,15000),online:false},fixture(4,40000,"buy_gnr"),fixture(5,42000,"buy_gnr")]};
test("rates asc for buys, desc for sells, offline last",()=>{
 const b=book(sample,100);
 assert.deepEqual(b.buy.map(r=>r.sats),[29000,30000,15000]);
 assert.deepEqual(b.sell.map(r=>r.sats),[42000,40000]);
});
test("stale, duplicate, invalid",()=>{
 assert.throws(()=>book(sample,146));assert.throws(()=>book(sample,60));
 assert.throws(()=>book({...sample,offers:[fixture(1),fixture(1)]},100));
 assert.equal(book({...sample,offers:[fixture(1,1.5)]},100).buy.length,0);
});
test("no fills outside limit, no partial completion or offline offer",()=>{
 const rows=book(sample,100).buy;
 assert.equal(preview(rows,true,2e10,300000000n,10,290000000),null);
 assert.equal(preview(rows,true,2e10,300000000n,10,null).sats,59000);
 assert.equal(preview(rows,true,3e10,300000000n,10,null),null);
 assert.equal(preview(rows,true,1e10,230000000n,10,null),null);
 assert.equal(preview(Array.from({length:4},(_,i)=>fixture(i)),true,4e10,300000000n,10,null),null);
});
test("partial rounds toward maker, exact satoshi floor",()=>{
 assert.equal(preview([fixture(1,30001)],true,5e9,300000000n,10,null).sats,15001);
 const rows=[fixture(2,29999,"buy_gnr")];
 assert.equal(preview(rows,false,5e9,300000000n,10,null).sats,14999);
 assert.equal(preview(rows,false,5e9,300000000n,10,299990000),null);
});
test("no decimal truncation or exponent",()=>{
 assert.equal(decimal("0.00000001",8),1);
 for (const x of ["1.000000009","1e2","-7","nan","","9007199254740992"]) assert.equal(decimal(x,8),null);
});
test("OHLC and volume use executions, empty time remains empty",()=>{
 const rows=[{at:15,gnr:1e8,sats:11},{at:22,gnr:1e8,sats:16},{at:200,gnr:2e8,sats:22}];
 const c=candles(rows,60);assert.deepEqual(c[0],{at:0,o:11,h:16,l:11,c:16,v:2e8,n:2});
 assert.equal(c.length,2);assert.equal(c[1].at,180);
});
test("every locale covers every key",async()=>{
 const {translations}=await load("terminal-locale.js"),{en}=await load("terminal-en.js");
 assert.equal(Object.keys(translations).length,9);
 for(const dict of Object.values(translations)) for(const key of Object.keys(en))assert(dict[key]);
});
