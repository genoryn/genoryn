// Local design preview. No wallet files, signing keys, peer connections or RPC.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import {randomUUID} from 'node:crypto';
import {createEngine} from '../../apps/krypton-extension/src/engine-mock.js';
const read=file=>fs.readFile(file,'utf8'), root='apps/krypton-wallet/src/';
const version=(await read('Cargo.toml')).match(/^version = "([^"]+)"/m)[1];
const assets=path.resolve('design/assets'), port=41783, host='127.0.0.1:'+port;
const memory=new Map(),engine=await createEngine({get:async k=>memory.get(k),set:async(k,v)=>memory.set(k,v)});
await engine.handle('POST','/api/wallets/add',JSON.stringify({name:'Aurora \u00b7 Demo',password:randomUUID()+'Aa7!'}));
const wallet=engine.wallet(), base=wallet.swaps[0];
for(let i=1;i<10;i++){
  const gnr=15+i*5, sats=gnr*(9700-i*10), created=base.created-i*80000;
  wallet.swaps.push({...base,id:'demo'+i,hash:i.toString().padStart(64,'0'),created,gnr_text:String(gnr),sats,
    btc_text:(sats/1e8).toFixed(8),role:i%2?'gnr_seller':'btc_seller',receive_text:i%2?(sats/1e8).toFixed(8)+' BTC':gnr+' GNR',
    log:[[created,'Swap requested.'],[created+120,'Swap complete: both sides were paid.']]});
}
const market=engine.market.bind(engine);
engine.market=()=>{
  const now=Math.floor(Date.now()/1000), snap=market();
  return {...snap,now,price_at:now-3,btc_usd_at:now-10,price_scaled:'9700000000',
    market:{...snap.market,status:'verified',freshness_secs:3}};
};
const types={'.css':'text/css','.js':'text/javascript','.svg':'image/svg+xml','.png':'image/png','.webp':'image/webp','.woff2':'font/woff2','.json':'application/json'};
const intro='<script>if(!localStorage.getItem("gk-theme"))localStorage.setItem("gk-theme","dark");localStorage.setItem("gk-auto-told","1");localStorage.setItem("gk-fx","low");'+
  'document.addEventListener("click",e=>{if(e.target.closest("a[href]:not([href^=\\"#\\"])")){e.preventDefault();e.stopPropagation()}},true);'+
  'window.open=()=>null;document.addEventListener("focusin",e=>{if(e.target.matches("input[type=password],textarea[id*=mnemonic i],textarea[id*=words i],textarea[id*=seed i]")){e.target.disabled=true;e.target.placeholder="Disabled in preview"}});</script>';
const demo='<button id="demoReceipt" type="button" class="btn" style="font-size:11px;padding:6px 10px;white-space:nowrap" title="Simulate an incoming 0.42 GNR payment. Test data only." onclick="simulateReceipt(this)">Demo \u00b7 +0.42 GNR</button>';
const js='<script>async function simulateReceipt(b){b.disabled=true;try{await fetch("/simulate",{method:"POST"});b.textContent="Demo \u00b7 Pending";setTimeout(()=>{b.disabled=false;b.textContent="Demo \u00b7 +0.42 GNR"},9500)}catch{b.disabled=false}}</script>';
const paths=new Set('state wallets btc board swaps trades trades/mine trades/summary contacts vaults refunds history address status fees addresses notifications info mining market settings'.split(' ').map(s=>'/api/'+s));
let pending=null;
function update(){
  engine.touch();
  if(pending&&Date.now()-pending.seen*1000>=9000){
    wallet.spendable+=pending.value;
    wallet.history.unshift({...wallet.history[0],id:'note:'+pending.txid,txid:'note:'+pending.txid,notice:pending.notice,amount:pending.value,time:pending.seen+9,height:engine.tipNow(),memo:'Simulated payment'});
    pending=null;
  }
}
async function answer(method,url,body){
  const name=url.split('?')[0];
  update();
  if(name==='/simulate'){
    if(!pending) pending={notice:randomUUID(),txid:randomUUID().replaceAll('-','').repeat(2),value:42000000,seen:Math.floor(Date.now()/1000)};
    return {};
  }
  if(name==='/api/news')return JSON.parse(await read(root+'news.json'));
  if(name==='/api/blocks')return [];
  if(name==='/api/chain')return url.includes('what=peers')?[]:null;
  if(name==='/api/stats')return {points:[],stats:[],range:'day'};
  if(name==='/api/node')return {running:false,enabled:false,peers:[],mode:'light'};
  if(name==='/api/privacy')return {mode:'off',status:'off',node:{running:false,mode:'light'},tor:{phase:'off'},gate:{ok:true,counts:{}},proxy:{active:false,set:false},sources:[],btc:{local:true,host:'localhost'},board:{host:'localhost'},updates:{auto:false}};
  if(name==='/api/btc'){
    const data=JSON.parse(await engine.handle('GET',name,null));
    return {...data,owner:engine.view(wallet).owner,btc_usd_at:Math.floor(Date.now()/1000)};
  }
  if(name==='/api/netmap'){
    const peers=Array.from({length:4},(_,i)=>({id:'p'+i,addr:'Demo '+i,version,height:engine.tipNow()}));
    const miners=Array.from({length:27},(_,i)=>({id:String(i+1).padStart(64,'0'),blocks:28-i,shares:128-i,hashrate:800000000}));
    return {tip:{height:engine.tipNow(),hashrate:19400000000},peers_total:peers.length,peers,miners_total:miners.length,miners,me:{owner:engine.view(wallet).owner},blocks:[]};
  }
  if(name==='/api/market')return engine.market();
  if(name==='/api/state'||name==='/api/incoming-status'){
    const data=JSON.parse(await engine.handle('GET','/api/state',null));
    const shared={network:'devnet',active:data.active,unlocked:true,synced_height:data.synced_height,incoming:pending?[pending]:[],balance:data.balance};
    if(name==='/api/incoming-status')return {...shared,ready:true,age_ms:0,mode:'local',stale:false,partial:false};
    return {...data,...shared,genesis:'0'.repeat(64),version,extension:false,market:engine.market(),settings:{...data.settings,language:'en'},miner:{running:false},tip:{...data.tip,network:'devnet',peers:4,hashrate:19400000000,supply:42e12}};
  }
  if(method==='GET'&&!paths.has(name))return {};
  return JSON.parse(await engine.handle(method,url,body||null));
}
const server=http.createServer(async(req,res)=>{
  const end=(code,type,body='')=>{res.writeHead(code,{'Content-Type':type});res.end(body)};
  res.setHeader('Cache-Control','no-store');
  res.setHeader('Content-Security-Policy',"default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; media-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'");
  res.setHeader('X-Content-Type-Options','nosniff');
  if(req.headers.host!==host||req.headers.origin&&req.headers.origin!=='http://'+host||req.headers['sec-fetch-site']==='cross-site')return end(403,'text/plain');
  const json=(x,status=200)=>end(status,'application/json',JSON.stringify(x));
  try{
    const {pathname:name,searchParams}=new URL(req.url,'http://'+host);
    if(name==="/simulate"&&req.method!=="POST")return end(405,"text/plain");
    if(!req.url.startsWith('/')||req.url.startsWith('//'))return end(400,'text/plain');
    if(req.method==='POST'){
      if(!['/simulate','/api/quick/quote','/api/address/check'].includes(name)||req.headers.origin!=='http://'+host)
        return json({error:'Preview only. No wallet actions or transactions are sent.'},403);
      let body=''; for await(const chunk of req){body+=chunk;if(body.length>8192)return end(413,'text/plain')}
      return json(await answer('POST',name,body));
    }
    if(req.method!=='GET')return end(405,'text/plain');
    if(name==='/'){
      const lang=searchParams.get('lang')||'en';
      let cat='';
      if(/^(de|ru|fr|es|pt|tr|zh-cn|ja|ko)$/.test(lang))cat='<script type="application/json" id="gk-i18n-data">'+(await read('apps/krypton-wallet/locales/build/'+lang+'.json')).replaceAll('</','<\\/')+'</script>';
      const head=await read('design/fx-head.html');
      const html=(await read(root+'ui.html')).replace('<!--FX_HEAD-->',()=>intro+cat+head).replace('<span id="net"',demo+'<span style="display:none" id="net"')
        .replace('</body>',js+'</body>').replace('<title>','<title>DEMO \u00b7 No real funds \u00b7 ');
      return end(200,'text/html; charset=utf-8',html);
    }
    if(name==='/api/qr')return end(200,'image/svg+xml','<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="100" height="100" fill="white"/><path d="M10 34V10H34 M66 10H90V34 M10 66V90H34 M66 90H90V66" stroke="#222" stroke-width="7" fill="none"/><text x="50" y="55" text-anchor="middle">DEMO</text></svg>');
    if(name.startsWith('/api/'))return json(await answer('GET',name+(searchParams.size?'?'+searchParams:'')));
    if(name.startsWith('/assets/')){
      const file=path.resolve(assets,decodeURIComponent(name.slice(8)));
      if(file.startsWith(assets+path.sep)&&types[path.extname(file)])return end(200,types[path.extname(file)],await fs.readFile(file));
    }
    end(404,'text/plain');
  }catch(e){if(e.code==='ENOENT')return end(404,'text/plain');json({error:e.message||'Unavailable in preview'},400)}
});
server.listen(port,'127.0.0.1',()=>console.log('Preview only \u00b7 http://'+host+'/'));
