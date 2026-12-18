// Synthetic desktop snapshots only. No calls to a node, board or funded wallet.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import {runInNewContext} from 'node:vm';

const ui=readFileSync(new URL('../src/ui.html',import.meta.url),'utf8');
function part(start,end){
  const a=ui.indexOf(start),b=ui.indexOf(end,a);
  assert.ok(a>=0&&b>a);
  return ui.slice(a,b);
}
const now=1797591111;
const offer=(id,listed=now)=>({id:id.toString(16).padStart(32,'0'),side:'sell_gnr',gnr:123456789,
  sats:12000,listed,expires_in:3600,online:true,board_online:true,mine:false,backed:true});
const book=(...offers)=>({offers_loaded:true,offers});
const funcs=part('function mkRecentOrders(', 'function mkPrints(');

test('recent orders are the newest 30 online funded offers on both sides, without mutating the book',()=>{
  const recent=runInNewContext(funcs+';mkRecentOrders',{});
  const asks=Array.from({length:40},(_,i)=>offer(i,now-42+i));
  const bid={...offer(45),side:'buy_gnr',backed:false,deposited:true};
  const list=book(...asks,bid);
  const rows=recent(list,now,0);
  assert.equal(rows.length,30);
  assert.equal(rows[0],bid);
  assert.equal(rows[1],asks.at(-1));
  assert.equal(list.offers[0],asks[0]);
  assert.equal(recent(list,now,16).length,0);
  assert.equal(recent({...list,offers_loaded:false},now,0).length,0);
  const bad=[{sats:9999},{sats:100000000001},{gnr:0},{gnr:1.1},{gnr:2100000000000001},
    {online:false},{mine:true,board_online:false},{id:'x'},{listed:now+1},{listed:null},
    {backed:false},{side:'buy_gnr'},{side:'unknown'},{expires_in:903}];
  const mixed=book(null,null,...bad.map((patch,i)=>({...offer(i),...patch})),offer(66),offer(66),bid);
  assert.deepEqual([...recent(mixed,now,4)],[bid]);
});

test('row review rechecks wallet, full ID and exact amounts before showing a local prompt',async()=>{
  const row=offer(1);
  const seen=[],warnings=[];
  const ctx={BD:book(row),CUR:'market',S:{active:{id:'test'},unlocked:true},QS:{},modalDone:false,matchBusy:false,
    Date:{now:()=>now*1000},boardReadAt:now*1000,T:String,toast:m=>warnings.push(m),
    loadBoard:async()=>{},bdFind:(...args)=>seen.push(args)};
  runInNewContext(funcs,ctx);
  await ctx.mkReviewOrder(row,'test');
  assert.equal(seen.length,1);
  assert.equal(seen[0][0],row.id);
  assert.deepEqual({...seen[0][2]},{id:row.id,side:'buy',atoms:row.gnr,sats:row.sats,until:now+120});
  for(const patch of [{gnr:row.gnr-1},{id:offer(2).id},{sats:12345},{listed:now-1},{board_online:false},{mine:true}]){
    ctx.BD=book({...row,...patch});await ctx.mkReviewOrder(row,'test');
  }
  assert.equal(warnings.length,6);
  ctx.BD=book(row);ctx.loadBoard=async()=>{ctx.S.active.id='other';};
  await ctx.mkReviewOrder(row,'test');
  assert.equal(seen.length,1);
});

test('wallet switch discards a pending board result and concurrent calls share one request',async()=>{
  let count=0,resolve;
  const ctx={S:{unlocked:true,active:{id:'A'}},BD:{},boardFlight:null,boardReadAt:0,
    api:url=>{assert.equal(url,'/api/board');count++;return new Promise(r=>resolve=r);}};
  runInNewContext(part('async function loadBoard(', '/* The expanded details'),ctx);
  const a=ctx.loadBoard(true),b=ctx.loadBoard();
  assert.equal(count,1);
  ctx.S.active.id='B';resolve(book(offer(1)));await Promise.all([a,b]);
  assert.equal(ctx.boardFlight,null);assert.equal(ctx.BD.offers,undefined);
});

test('single visible Exchange timer interleaves board-only refreshes with normal swaps',()=>{
  const requests=[];
  const ctx={S:{unlocked:true},document:{hidden:false},CUR:'market',TRADE:['market','swap'],boardFlight:null,
    boardReadAt:0,tabOn:t=>t===ctx.CUR,loadBoard:fast=>requests.push(fast),loadSwaps:()=>requests.push('swaps'),btcLoad:()=>requests.push('btc')};
  runInNewContext(part('let tradeHalf=false;', 'setInterval(tradeTick,'),ctx);
  ctx.tradeTick();ctx.tradeTick();
  assert.deepEqual(requests,[true,'swaps','btc']);
  ctx.boardFlight={};ctx.tradeTick();
  ctx.document.hidden=true;ctx.tradeTick();ctx.tradeTick();
  ctx.document.hidden=false;ctx.S.unlocked=false;ctx.tradeTick();
  ctx.S.unlocked=true;ctx.boardFlight=null;ctx.CUR='swap';ctx.tradeTick();
  assert.equal(requests.length,3);
  assert.match(part('id="tab-market"', 'class="mk-venue"'),/mk-publish" onclick="mkOpenPublish\(\)" aria-controls="mkOffer"/);
});
