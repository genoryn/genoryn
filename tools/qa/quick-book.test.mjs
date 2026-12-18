// The public fallback can suggest only whole online offers. It never fills a
// partial Quick Swap by itself. Use the same asset as the trading domains.
import assert from "node:assert/strict";
import test from "node:test";
import {readFileSync} from "node:fs";
const source=readFileSync(new URL("../../website/assets/terminal-math.js",import.meta.url));
const {book,wholeAlternative,preview}=await import("data:text/javascript;base64,"+source.toString("base64"));
const ask=(i,gnr,sats,overrides={})=>({id:i.toString(16).padStart(32,"0"),side:"sell_gnr",
  gnr,sats,online:true,expires:1000,listed:50,...overrides});
const bid=(i,gnr,sats,overrides={})=>ask(i,gnr,sats,{...overrides,side:"buy_gnr"});
const snap=offers=>book({now:100,trades:[],offers,pending:[]},100);

test("a failed Quick Swap leaves whole listings individually reviewable",()=>{
  const rows=snap([ask(2,500e8,151000),ask(1,250e8,80000),ask(3,2000e8,500000)]).buy;
  assert.equal(preview(rows,true,1000e8,300000000n,20,null),null);
  assert.equal(wholeAlternative(rows,true,1000e8,null,100).id,rows[1].id);
  assert.equal(wholeAlternative(rows,true,249e8,null,100),null);
  assert.equal(wholeAlternative(rows,true,1000e8,301999999,100),null);
  assert.equal(wholeAlternative(rows,true,1000e8,302000000,100).sats,151000);
});

test("manual alternatives respect the price floor and do not change sides",()=>{
  const rows=snap([bid(1,500e8,151000),bid(2,500e8,155000)]).sell;
  assert.equal(wholeAlternative(rows,false,500e8,310000000,100).sats,155000);
  assert.equal(wholeAlternative(rows,false,500e8,310000001,100),null);
  assert.equal(wholeAlternative(rows,true,500e8,null,100),null);
});

test("a visually identical rounded rate cannot bypass a limit by one GNR atom",()=>{
  const tooHigh=ask(1,700e8-1,210000);
  const tooLow=bid(2,700e8+1,210000);
  assert.equal(wholeAlternative([tooHigh],true,1000e8,300000000,100),null);
  assert.equal(wholeAlternative([tooLow],false,1000e8,300000000,100),null);
});

test("offline, expired, invalid and oversized rows cannot be suggested",()=>{
  const bad=[ask(1,500e8,150000,{online:false}),ask(2,500e8,150000,{expires:100}),
     ask(3,500e8,0),ask(4,500e8,9999),ask(5,500e8,100000000001),ask(6,100e8,25000,{id:"x"}),
     ask(7,100.0001,54000),ask(8,Infinity,35000)];
  assert.equal(wholeAlternative(bad,true,1000e8,null,100),null);
  for(const limit of [0,undefined,-1,NaN,Infinity,3.4,"300"]){
    assert.equal(wholeAlternative([ask(1,500e8,150000)],true,1000e8,limit,100),null);
  }
});
