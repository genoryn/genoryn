/* Offline visual regression QA using existing synthetic mock data, never real wallet files. */
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { createEngine } from '../../apps/krypton-extension/src/engine-mock.js';
const require = createRequire(import.meta.url);
const {chromium} = require(process.env.PLAYWRIGHT_DIR || 'playwright');
const news=JSON.parse(await fs.readFile('apps/krypton-wallet/src/news.json','utf8'));
const version=(await fs.readFile('Cargo.toml','utf8')).match(/^version = "(\d+\.\d+\.\d+)"/m)[1];
const root=process.cwd(), out=path.join(root,'target/design-qa/wallets');
await fs.mkdir(out,{recursive:true});
const memory=new Map();
const engine=await createEngine({get:async k=>memory.get(k),set:async(k,v)=>memory.set(k,v)});
await engine.handle('POST','/api/wallets/add',JSON.stringify({name:'Visual QA synthetic',password:'Disposable visual fixture 8362!'}));
const failures=[],fixtureMisses=new Set(),reports=[];
const desktop=(await fs.readFile('apps/krypton-wallet/src/ui.html','utf8')).replace('<!--FX_HEAD-->',await fs.readFile('design/fx-head.html','utf8'));
const types={'.html':'text/html','.css':'text/css','.js':'text/javascript','.json':'application/json','.svg':'image/svg+xml','.png':'image/png','.webp':'image/webp','.woff2':'font/woff2'};
async function answer(method,url,body){
 if(url==='/api/news')return news;
 try {
  const data=JSON.parse(await engine.handle(method,url,body?JSON.stringify(body):null));
  if(url.split('?')[0]==='/api/state')Object.assign(data,{genesis:'0'.repeat(64),version,settings:{...data.settings,language:'en'},miner:{running:false},tip:{...data.tip,peers:0,hashrate:0,supply:0}});
  return data;
 }catch(e){
  const name=url.split('?')[0];fixtureMisses.add(name);
  if(name==='/api/blocks')return [];
  if(name==='/api/chain')return new URL(url,'http://localhost').searchParams.get('what')==='peers'?[]:null;
  if(name==='/api/privacy')return {mode:'off',status:'off',node:{port:30333,running:false,mode:'light'},tor:{phase:'off'},gate:{ok:true,counts:{}},proxy:{active:false,set:false},sources:[],btc:{local:true,host:'localhost'},board:{host:'localhost'},updates:{auto:true}};
  if(name==='/api/dev')return {public:'http://127.0.0.1:32334',own_rpc:'http://127.0.0.1:32334',info:{}};
  if(name==='/api/stats')return {points:[],stats:[],range:'day'};
  if(name==='/api/node')return {running:false,enabled:false,peers:[],mode:'light'};
  if(name==='/api/qr')return '';
  return {};
 }
}
const server=http.createServer(async(req,res)=>{
 try{
  const url=new URL(req.url,'http://localhost');
  if(url.pathname==='/fixture-api'){
   let text='';for await(const b of req)text+=b;
   const msg=JSON.parse(text);
   const data=msg.type==='hello'?{mock:true,version}:{ok:true,data:await answer(msg.method,msg.path,msg.body)};
   res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify(data));return;
  }
  if(url.pathname.startsWith('/api/')){
   let text='';for await(const b of req)text+=b;
   const data=await answer(req.method,req.url,text?JSON.parse(text):null);
   res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify(data));return;
  }
  if(url.pathname==='/desktop.html'){res.writeHead(200,{'Content-Type':'text/html'});res.end(desktop);return;}
  let base,relative;
  if(url.pathname.startsWith('/extension/')){base=path.join(root,'apps/krypton-extension/dist-mock/extension');relative=url.pathname.slice('/extension/'.length);}
  else if(url.pathname.startsWith('/assets/')){base=path.join(root,'design/assets');relative=url.pathname.slice('/assets/'.length);}
  else {res.writeHead(404);res.end();return;}
  const dest=path.resolve(base,decodeURIComponent(relative));if(!dest.startsWith(base+path.sep))throw Error('path');
  res.writeHead(200,{'Content-Type':types[path.extname(dest)]||'application/octet-stream'});res.end(await fs.readFile(dest));
 }catch(e){res.writeHead(404);res.end();}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const base='http://127.0.0.1:'+server.address().port;
const browser=await chromium.launch({headless:true,channel:'chrome'});
try {
 const cases = ['popup','tab','desktop'].flatMap(surface=>['dark','light'].map(theme=>({surface,theme,lang:'en'})));
 cases.push(...['de','fr','es','pt','ru','tr','zh-cn','ja','ko'].map(lang=>({surface:'popup',theme:'dark',lang})));
 for(const {surface,theme,lang} of cases.filter(c=>(!process.argv.includes('--desktop-only')||c.surface==='desktop')&&(!process.argv.includes('--popup-locales')||c.surface==='popup'&&c.theme==='dark'))){
   const width=surface==='popup'?360:1440,height=surface==='popup'?650:980;
   const page=await browser.newPage({viewport:{width,height},reducedMotion:'reduce'});
   const errors=[];page.on('pageerror',e=>errors.push(e.message));
   await page.route('**/*',r=>r.request().url().startsWith(base)||r.request().url().startsWith('data:')?r.continue():r.abort());
   await page.addInitScript(({theme,base,surface,lang,version})=>{
    localStorage.setItem('gk-theme',theme);localStorage.setItem('gk-fx','low');localStorage.setItem('gk-auto-told','1');
    if(surface!=='desktop'){
     const prefs={'ui:prefs':{lang}};
     window.chrome={runtime:{getURL:p=>base+'/extension/'+p,getManifest:()=>({version}),sendMessage:async msg=>(await fetch(base+'/fixture-api',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(msg)})).json(),connect:()=>({onDisconnect:{addListener:()=>{}},postMessage:()=>{}})},storage:{local:{get:async key=>({[key]:prefs[key]}),set:async values=>Object.assign(prefs,values)}},tabs:{create:()=>{}}};
    }
   },{theme,base,surface,lang,version});
   await page.goto(base+(surface==='desktop'?'/desktop.html':'/extension/'+(surface==='popup'?'popup.html':'app.html')),{waitUntil:'networkidle'});
   await page.waitForTimeout(700);
   const views=lang!=='en'?['home','send','settings']:surface==='desktop'?['wallet','history','security','settings','about','swap','market','vaults','node','mining','contacts','refunds','privacy','news','dev','network','netmap']:['home','send','receive','history','contacts','wallets','security','settings','about'];
   for(const view of views){
    if(surface==='desktop')await page.evaluate(v=>window.goTab(v),view);
    else await page.evaluate(v=>{location.hash='#'+v},view);
    await page.waitForTimeout(250);
    const result=await page.evaluate(()=>({width:innerWidth,overflow:document.documentElement.scrollWidth-innerWidth,text:document.body.innerText.length,title:document.querySelector('#pgTitle')?.textContent||document.querySelector('main h2')?.textContent,primary:[...document.querySelectorAll('.btn-primary')].filter(e=>e.getBoundingClientRect().width>0).slice(0,5).map(e=>({background:getComputedStyle(e).backgroundColor,color:getComputedStyle(e).color}))}));
    const label=surface+'-'+(view==='news'?'updates':view)+'-'+theme+(lang==='en'?'':'-'+lang);
    await page.screenshot({path:path.join(out,label+'.png')});
    reports.push({label,...result});
    if(result.overflow>1)failures.push(label+' overflow '+result.overflow);
    if(result.text<100)failures.push(label+' empty');
   }
   reports.push({surface,theme,lang,errors});
   failures.push(...errors.map(error=>surface+' '+theme+' '+lang+': '+error));
   await page.close();
 }
 await fs.writeFile(path.join(out,process.argv.includes('--desktop-only')?'desktop-report.json':process.argv.includes('--popup-locales')?'popup-locales-report.json':'report.json'),JSON.stringify({reports,failures,fixtureMisses:[...fixtureMisses]},null,2));
 console.log(JSON.stringify({screenshots:reports.filter(r=>r.label).length,failures,pageErrors:reports.filter(r=>r.errors?.length).map(r=>({surface:r.surface,theme:r.theme,errors:r.errors})),fixtureMisses:[...fixtureMisses],output:out},null,2));
 if(failures.length)process.exitCode=1;
}finally{await browser.close();await new Promise(r=>server.close(r));}
