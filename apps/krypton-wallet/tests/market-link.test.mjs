// Exercise the notice and both wallet adapters without a live wallet, network or trade.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const page=readFileSync(new URL("../src/ui.html",import.meta.url),"utf8");
const part=(a,b)=>page.slice(page.indexOf(a),page.indexOf(b,page.indexOf(a)));
const scripts=part("function mkDraftAllowed()", "function matchAtoms(") +
  part("let marketNotice=null", "async function refresh()");
const offer={kind:"offer",id:"a".repeat(32)};
const sell={kind:"quick",side:"sell",atoms:18_500_003};
function rig(draft=offer) {
  const calls=[], events=[], fields=new Map();
  const request="5".repeat(32);
  let shown=false;
  function $(k){
    if(!fields.has(k)) fields.set(k,{classList:{contains:()=>true},focus:()=>{}});
    return fields.get(k);
  }
  const ctx={
    $, T:String, WIN:"", adding:false, modalDone:null, QS:{}, matchBusy:false,
    document:{hidden:false,querySelector:s=>({click:()=>events.push(s)})}, window:{},
    S:{network:"mainnet",exists:true,active:{id:"owner"},unlocked:true,
      market_review:{request,draft,remaining_ms:120000}},
    show:()=>{shown=true;},hide:()=>{shown=false;}, clearTimeout(){},setTimeout(){},
    toast(){},refresh(){}, performance:{now:()=>0},
    goTab:s=>events.push(s),bdFind:(id,draft,order)=>events.push(order?[id,draft,order]:[id,draft]),qsUnit:u=>events.push(u),
    async api(path,payload) {
      calls.push([path,JSON.parse(JSON.stringify(payload))]);
      return {ok:true,draft};
    }
  };
  runInNewContext(scripts,ctx);
  return {ctx,calls,events,shown:()=>shown,paint:ctx.renderMarketNotice,
    click:(dismiss=false,trusted=true)=>ctx.actOnMarketDraft({isTrusted:trusted},dismiss)};
}

test("website drafts stay inert until a trusted user decision in the main wallet",async()=>{
  const x=rig();
  x.paint();x.paint();
  assert.ok(x.shown());
  assert.equal(x.ctx.$("marketDraftDetail").textContent,"Offer · "+offer.id);
  await x.click(false,false);
  assert.deepEqual(x.events,[]);
  assert.deepEqual(x.calls,[]);
  await Promise.all([x.click(),x.click()]);
  assert.deepEqual(x.calls,[["/api/window",{tab:"main",finish_review:{
    request:"5".repeat(32),wallet:"owner",dismiss:false
  }}]]);
  assert.deepEqual(x.events,["market",[offer.id,true]]);
});

test("dismiss discards the draft, while review prefills only GNR quantity and side",async()=>{
  const a=rig(sell);
  a.paint();
  assert.equal(a.ctx.$("marketDraftDetail").textContent,"Sell · 0.18500003 GNR");
  await a.click(true);
  assert.equal(a.calls[0][1].finish_review.dismiss,true);
  assert.deepEqual(a.events,[]);
  assert.ok(!a.shown());
  const b=rig(sell);
  b.paint();
  await b.click();
  assert.deepEqual(b.events,["swap",'#qsSide [data-s="sell"]',"gnr"]);
  assert.equal(b.ctx.$("qsAmt").value,"0.18500003");
});

test("no takeover of a modal, locked wallet, popout, other network or busy wallet",async()=>{
  for(const change of [c=>c.WIN="market", c=>c.S.unlocked=false, c=>c.modalDone=()=>{},
      c=>c.S.network="devnet", c=>c.QS.busy=true, c=>c.adding=true, c=>c.S.working=true,
      c=>c.S.market_review.remaining_ms=0,c=>c.S.market_review.request="<draft>"]){
    const x=rig();change(x.ctx);x.paint();
    await x.click();
    assert.ok(!x.shown());
    assert.deepEqual(x.calls,[]);
    assert.deepEqual(x.events,[]);
  }
  for(const bad of [{...offer,id:"<img>"},{...sell,side:"post"},{...sell,atoms:0},{...sell,atoms:2100000000000001}]){
    const x=rig(bad);x.paint();await x.click();
    assert.ok(!x.shown());assert.deepEqual(x.calls,[]);
  }
});

test("the reviewed draft must still match the notice and active wallet on reply",async()=>{
  for(const change of [c=>c.S.unlocked=false,c=>c.S.active.id="other",c=>c.modalDone=true,
      c=>c.performance.now=()=>120000,c=>c.document.hidden=true,c=>c.api=async()=>({ok:true,draft:sell})]){
    const x=rig();
    x.paint();
    const api=x.ctx.api;
    x.ctx.api=async(...args)=>{
      change(x.ctx);
      return x.ctx.api!==wrapped?x.ctx.api(...args):api(...args);
    };
    const wrapped=x.ctx.api;
    await x.click();
    assert.equal(x.calls.length+(x.ctx.api!==wrapped?1:0),1);
    assert.deepEqual(x.events,[]);
  }
});

test("whole order request carries only the exact current offer after manual review", async()=>{
  const until=Math.floor(Date.now()/1000)+110;
  const d={kind:"order",id:offer.id,side:"buy",atoms:100000000,sats:50000,until};
  const x=rig(d);
  x.paint();
  assert.deepEqual(x.events,[]);
  await x.click();
  assert.deepEqual(x.events,["market",[offer.id,true,d]]);
  assert.deepEqual(x.calls.map(c=>c[0]),["/api/window"]);
  for(const edit of [{until:until-300},{sats:0},{side:"pay"},{atoms:1.5},{id:"wrong"}]){
    const y=rig({...d,...edit});y.paint();await y.click();
    assert.deepEqual(y.calls,[]);
    assert.deepEqual(y.events,[]);
  }
  for(const replacement of [{sats:50001},{side:"sell"},{id:"f".repeat(32)},{until:until+1}]){
    const y=rig(d);y.paint();
    y.ctx.api=async()=>({ok:true,draft:{...d,...replacement}});
    await y.click();
    assert.deepEqual(y.events,[]);
  }
});

const publish=(side="buy")=>({
  kind:"publish",side,atoms:12_345_678_901,sats:10_055,until:Math.floor(Date.now()/1000)+90
});
function publishRig(draft=publish()){
  const x=rig(draft), {$}=x.ctx;
  const sideButtons=["buy_gnr","sell_gnr"].map(s=>{
    const classes=new Set();
    return {dataset:{s},classList:{
      toggle(name,on){if(on)classes.add(name);else classes.delete(name);},
      contains:name=>classes.has(name)
    },setAttribute(key,value){this[key]=value;},click(){this.onclick();}};
  });
  x.ctx.document.querySelectorAll=selector=>selector==="#bdSide button"?sideButtons:[];
  x.ctx.document.querySelector=selector=>sideButtons.find(b=>selector==='#bdSide [data-s="'+b.dataset.s+'"]');
  Object.assign(x.ctx,{bdMaxPending:false,bdSide:"buy_gnr",bdFolSet(){},bdAutoSet(){},
    bdBalSet(){},bdPer(){}});
  // Exercise the real side selector so a buy ticket cannot silently become a sale.
  runInNewContext(part("document.querySelectorAll('#bdSide button').forEach(b=>b.onclick", "/* The Bitcoin balance on the offer form."), x.ctx);
  $("bdForm").parentElement=$("bdFormHome");
  $("tab-publish").classList.contains=()=>false;
  $("matchEnable").checked=$("bdAuto").checked=$("bdFol").checked=true;
  $("bdBal").checked=false;
  $("matchBps").value="100";
  $("bdDur").value="8760";
  return x;
}
test("publish offers prefill exact amounts and explicit side only after review, with no automatic match or submission",async()=>{
  for(const side of ["sell","buy"]){
    const d=publish(side);
    const x=publishRig(d), {$}=x.ctx;
    x.paint();
    assert.equal($("marketDraftDetail").textContent,
      "Publish an offer · "+(side==="sell"?"Sell":"Buy")+" · 123.45678901 GNR · 0.00010055 BTC");
    await x.click(false,false);
    assert.deepEqual(x.events,[]);
    assert.deepEqual(x.calls,[]);
    await x.click();
    assert.deepEqual(x.events,["publish"]);
    assert.deepEqual(x.calls.map(([p])=>p),["/api/window"]);
    assert.equal(x.ctx.bdSide,side+"_gnr");
    for(const button of x.ctx.document.querySelectorAll("#bdSide button")){
      assert.equal(button["aria-pressed"],String(button.dataset.s===side+"_gnr"));
    }
    assert.equal($("bdGnr").value,"123.45678901");
    assert.equal($("bdBtc").value,"0.00010055");
    for(const id of ["matchEnable","bdAuto","bdFol"])assert.equal($(id).checked,false);
    assert.equal($("bdBal").checked,true);
    assert.equal($("bdDur").value,"24");
    assert.equal($("matchBps").value,"0");
    x.ctx.S.unlocked=false;
    x.paint();
    assert.equal($("bdGnr").value,"");
    assert.equal($("bdBtc").value,"");
  }
});
test("web publish drafts cannot replace a local draft or race a local edit",async()=>{
  for(const id of ["bdGnr","bdBtc","bdLim","bdMar","bdTrig","bdAddr","bdAutoMin"]){
    const x=publishRig();
    x.ctx.$(id).value="existing";
    x.paint();await x.click();
    assert.deepEqual(x.events,[]);
    assert.deepEqual(x.calls,[]);
    assert.equal(x.ctx.$(id).value,"existing");
    await x.click(true);
    assert.equal(x.calls[0][1].finish_review.dismiss,true);
  }
  for(const blocked of ["pending","edit","switch","locked"]){
    const d=publish(), x=publishRig(d);
    x.ctx.api=async()=>{
      if(blocked==="pending")x.ctx.bdMaxPending=true;
      if(blocked==="edit")x.ctx.$("bdBtc").value="0.123";
      if(blocked==="switch")x.ctx.S.active.id="other";
      if(blocked==="locked")x.ctx.S.unlocked=false;
      return {ok:true,draft:d};
    };
    x.paint();await x.click();
    assert.deepEqual(x.events,[]);
    if(blocked==="edit")assert.equal(x.ctx.$("bdBtc").value,"0.123");
  }
});
test("publish rejects stale, changed, malformed or additional fields",async()=>{
  const d=publish();
  for(const edit of [{side:"pay"},{atoms:5120},{atoms:2100000000000001},{sats:9999},
    {sats:100000000001},{sats:10001.5},{atoms:"5121"},{until:d.until-300},{until:d.until+300},
    {address:"btc"},{auto:true},{hours:1},{match:true}]){
    const x=publishRig({...d,...edit});x.paint();await x.click();
    assert.deepEqual(x.calls,[]);
    assert.deepEqual(x.events,[]);
  }
  for(const edit of [{kind:"quick"},{side:"sell"},{atoms:d.atoms+1},{sats:d.sats+1},{until:d.until+1}]){
    const x=publishRig(d);
    x.ctx.api=async()=>({ok:true,draft:{...d,...edit}});
    x.paint();await x.click();
    assert.deepEqual(x.events,[]);
  }
});
