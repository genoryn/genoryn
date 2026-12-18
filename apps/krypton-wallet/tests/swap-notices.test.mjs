import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const html=readFileSync(new URL('../src/ui.html',import.meta.url),'utf8');
function section(start,end) {
  const a=html.indexOf(start), b=html.indexOf(end,a);
  assert.ok(a>=0 && b>a);
  return html.slice(a,b);
}
const done=id=>({id,finished:true,stage:'done'});
const live=id=>({id,finished:false,stage:'locked'});
function fixture(){
  const alerts=[],calls=[];
  const box={classList:{toggle(){}},setAttribute(){}};
  const c=vm.createContext({
    S:{unlocked:true,active:{id:'a'},network:'devnet'},EV:{w:'a',open:1},
    $:()=>box, document:{querySelectorAll:()=>[]},CUR:'wallet',
    show(){}, hide(){}, T:x=>x, TR:x=>x, TE:x=>x, Tn:()=>'', GKI18N:{num:String},
    loadBoard(){}, swapCard:()=>'', swapDone:()=>'', swMirror:()=>'', SW:{},
    api:()=>new Promise(resolve=>calls.push(swaps=>resolve({swaps}))),
    swapCelebrate:s=>alerts.push(s.id),
  });
  vm.runInContext(section('let swapWatch=null;', 'const swLeft=')+section('function needsSwapAttention(', 'async function unlockWorkWallet('),c);
  const send=async items=>{const flight=c.loadSwaps();calls.shift()(items);await flight;};
  return {c,alerts,calls,send};
}

test('history never opens a receipt on startup, restart, wallet switch or re-unlock',async()=>{
  const history=Array.from({length:950},(_,i)=>done('swap-'+i));
  for(let restart=0;restart<2;restart++){
    const {c,alerts,send}=fixture();
    await send(history); await send(history.slice().reverse());
    await send([...history,done('late-history-row'),live('a-only')]);
    c.S.active.id='b';await send([done('a-only'),live('unrelated')]);
    c.S.network='mainnet';await send([done('unrelated'),live('lock')]);
    c.S.unlocked=false;c.renderWork();
    c.S.unlocked=true;await send([done('lock')]);
    assert.deepEqual(alerts,[]);
  }
  assert.equal(html.includes('gk-done-seen'),false);
});
test('celebrate a live completion once and never celebrate refunds or failed swaps',async()=>{
  const {alerts,send}=fixture();
  await send([live('x'),live('refund'),live('fail')]);
  await send([{...done('refund'),stage:'refunded'},{...done('fail'),stage:'failed'}]);
  assert.deepEqual(alerts,[]);
  await send([done('x')]);await send([done('x')]);
  await send([live('x')]);await send([done('x')]);
  assert.deepEqual(alerts,['x']);
});
test('slow replies cannot restore another wallet or an older polling result', async()=>{
  const {c,alerts,calls,send}=fixture();
  await send([live('a')]);
  const old=c.loadSwaps();c.S.active.id='b';const stale=c.loadSwaps();const latest=c.loadSwaps();
  calls.pop()([done('b')]);await latest;
  calls.pop()([live('b')]);await stale;
  calls.pop()([done('a')]);await old;
  assert.equal(c.SW.swaps[0].id,'b');
  assert.equal(c.SW.swaps[0].stage,'done');
  await send([done('b')]);assert.deepEqual(alerts,[]);
});
test('locked-wallet prompt ignores passive watches but preserves real and unverified risks',()=>{
  const {c}=fixture();
  c.S.wallet_names=[
    {id:'passive',work:true,swap_attention:false},
    {id:'risk',work:true,swap_attention:true},
    {id:'legacy',work:true},
    {id:'legacy-empty',work:false},
    {id:'open',work:true,swap_attention:true,unlocked:true}];
  assert.deepEqual(Array.from(c.workWallets(),w=>w.id),['risk','legacy']);
});
