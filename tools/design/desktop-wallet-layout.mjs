/* Isolated desktop UI regression: synthetic balances/work warnings, no live wallet. */
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import {createRequire} from 'node:module';
import {createEngine} from '../../apps/krypton-extension/src/engine-mock.js';
const require=createRequire(import.meta.url);
const {chromium}=require(process.env.PLAYWRIGHT_DIR||'playwright');
const news=JSON.parse(await fs.readFile('apps/krypton-wallet/src/news.json','utf8'));
const version=(await fs.readFile('Cargo.toml','utf8')).match(/^version = "(\d+\.\d+\.\d+)"/m)[1];
const root=process.cwd(),out=path.join(root,'target/design-qa/desktop-'+version);
await fs.mkdir(out,{recursive:true});
const memory=new Map(),engine=await createEngine({get:async key=>memory.get(key),set:async(key,value)=>memory.set(key,value)});
await engine.handle('POST','/api/wallets/add',JSON.stringify({name:'Synthetic desktop fixture',password:'Disposable visual fixture 8362!'}));
let amount=102205775374,pending=true,unlocked=true;
const desktop=(await fs.readFile('apps/krypton-wallet/src/ui.html','utf8')).replace('<!--FX_HEAD-->',await fs.readFile('design/fx-head.html','utf8'));
const types={'.html':'text/html','.css':'text/css','.js':'text/javascript','.json':'application/json','.svg':'image/svg+xml','.png':'image/png','.webp':'image/webp','.woff2':'font/woff2'};
const failures=[],reports=[],pageErrors=[],posts=[];
async function answer(method,url,body){
  if(url==='/api/news')return news;
  if(method==='POST')posts.push(url);
  try{
    const data=JSON.parse(await engine.handle(method,url,body?JSON.stringify(body):null));
    if(url.split('?')[0]==='/api/wallets')Object.assign(data.total,{total:amount,spendable:amount});
    if(url.split('?')[0]==='/api/state')Object.assign(data,{genesis:'0'.repeat(64),version,network:'mainnet',unlocked,balance:{...data.balance,total:amount,spendable:amount},wallet_count:4,settings:{...data.settings,language:'en'},miner:{running:false},tip:{...data.tip,peers:0,hashrate:0,supply:0},wallet_names:[{...data.active,unlocked,work:!unlocked},...Array.from({length:3},(_,index)=>({id:'synthetic-locked-'+index,name:'Pending fixture '+(index+1),unlocked:false,work:pending}))]});
    return data;
  }catch{
    const name=url.split('?')[0];
    if(name==='/api/blocks')return [];
    if(name==='/api/chain')return new URL(url,'http://localhost').searchParams.get('what')==='peers'?[]:null;
    if(name==='/api/privacy')return {mode:'off',status:'off',node:{port:30333,running:false,mode:'light'},tor:{phase:'off'},gate:{ok:true,counts:{}},proxy:{active:false,set:false},sources:[],btc:{local:true,host:'localhost'},board:{host:'localhost'},updates:{auto:true}};
    if(name==='/api/stats')return {points:[],stats:[],range:'day'};
    if(name==='/api/node')return {running:false,enabled:false,peers:[],mode:'light'};
    if(name==='/api/qr')return '';
    return {};
  }
}
const server=http.createServer(async(req,res)=>{
  try{
    const url=new URL(req.url,'http://localhost');
    if(url.pathname.startsWith('/api/')){
      let text='';for await(const chunk of req)text+=chunk;
      const payload=JSON.stringify(await answer(req.method,req.url,text?JSON.parse(text):null));
      res.writeHead(200,{'Content-Type':'application/json'});res.end(payload);return;
    }
    if(url.pathname==='/desktop.html'){res.writeHead(200,{'Content-Type':'text/html'});res.end(desktop);return;}
    if(!url.pathname.startsWith('/assets/'))throw Error('path');
    const base=path.join(root,'design/assets'),file=path.resolve(base,decodeURIComponent(url.pathname.slice('/assets/'.length)));
    if(!file.startsWith(base+path.sep))throw Error('path');
    const asset=await fs.readFile(file);
    res.writeHead(200,{'Content-Type':types[path.extname(file)]||'application/octet-stream'});res.end(asset);
  }catch{res.writeHead(404);res.end();}
});
await new Promise(done=>server.listen(0,'127.0.0.1',done));
const base='http://127.0.0.1:'+server.address().port,browser=await chromium.launch({headless:true,channel:'chrome'});
function check(label,condition,detail){if(!condition)failures.push(label+': '+JSON.stringify(detail));}
try{
  for(const theme of ['dark','light'])for(const width of [320,360,600,1080,1440,1920]){
    amount=102205775374;pending=true;unlocked=true;
    const page=await browser.newPage({viewport:{width,height:980},reducedMotion:'reduce'});
    page.on('pageerror',error=>pageErrors.push({theme,width,error:error.message}));
    await page.route('**/*',route=>route.request().url().startsWith(base)||route.request().url().startsWith('data:')?route.continue():route.abort());
    await page.addInitScript(theme=>{localStorage.setItem('gk-theme',theme);localStorage.setItem('gk-fx','low');localStorage.setItem('gk-auto-told','1');sessionStorage.setItem('gk-tab','wallet');},theme);
    await page.goto(base+'/desktop.html',{waitUntil:'networkidle'});
    await page.waitForSelector('#tab-wallet .bal-main');
    await page.waitForSelector('#splash',{state:'detached'});
    await page.evaluate(()=>document.fonts.ready);
    for(const value of [1,102205775374,2099999999999999]){
      amount=value;await page.evaluate(async()=>{await refresh();await loadWallets();await new Promise(requestAnimationFrame);});
      const geometry=await page.evaluate(()=>{
        const row=document.querySelector('.bal-main'),number=document.querySelector('#bal'),unit=row.querySelector('small'),a=number.getBoundingClientRect(),b=unit.getBoundingClientRect();
        const hint=document.querySelector('#workHint');
        const total=document.querySelector('#wbTotal'),range=document.createRange();
        range.selectNodeContents(total.lastChild);
        return {text:number.textContent,font:getComputedStyle(number).fontSize,adjacent:a.right<=b.left+1&&b.top<a.bottom&&b.bottom>a.top,rowOverflow:row.scrollWidth-row.clientWidth,numberOverflow:number.scrollWidth-number.clientWidth,pageOverflow:document.documentElement.scrollWidth-innerWidth,warningHidden:document.querySelector('#workBar').classList.contains('hidden'),hintVisible:!!hint.getClientRects().length,hintHeight:hint.getBoundingClientRect().height,hintOverflow:hint.scrollWidth-hint.clientWidth,total:total.textContent,totalLines:range.getClientRects().length,totalOverflow:total.scrollWidth-total.clientWidth};
      });
      reports.push({theme,width,value,...geometry});
      check('balance stays beside GNR',geometry.adjacent,{theme,width,value,...geometry});
      check('all wallets total keeps GNR on one line',geometry.total===geometry.text+' GNR'&&geometry.totalLines===1&&geometry.totalOverflow<=1,{theme,width,value,...geometry});
      check('balance never clips or overflows',geometry.rowOverflow<=1&&geometry.numberOverflow<=1&&geometry.pageOverflow<=1,{theme,width,value,...geometry});
      check('home keeps only the compact navigation badge',geometry.warningHidden&&(width<1080||geometry.hintVisible)&&geometry.hintHeight<=22&&geometry.hintOverflow<=1,{theme,width,...geometry});
    }
    if(width===360||width===1440)await page.screenshot({path:path.join(out,`home-${width}-${theme}.png`)});
    if(width===1440){
      const hint=page.locator('nav.tabs button[data-tab="swap"] #workHint');
      check('only Swap navigation shows a count',await hint.textContent()==='3'&&(await hint.getAttribute('aria-label')).includes('Swaps need attention')&&await page.locator('.pg-head #workHint').count()===0,theme);
      await hint.click();
      check('compact hint opens full swap action',await page.locator('#workBar').isVisible()&&await page.locator('#workBtn').isVisible(),theme);
      for(const view of ['swap','swaps']){
        await page.evaluate(view=>goTab(view),view);
        const correct=await page.locator('#workBar').evaluate((element,view)=>element.parentElement.id==='tab-'+view&&!element.classList.contains('hidden'),view);
        check('full warning belongs to swap-related view',correct,{theme,view});
      }
      await page.evaluate(()=>goTab('swaps'));
      await page.screenshot({path:path.join(out,`swaps-${theme}.png`)});
      for(const view of ['wallet','history','security','market','publish','trades','refunds']){
        await page.evaluate(view=>goTab(view),view);
        check('other views keep compact indication',await page.locator('#workHint').isVisible()&&!await page.locator('#workBar').isVisible(),{theme,view});
      }
      await page.evaluate(()=>{void offerUpdate({version:'99.0.0-synthetic',can_install:false},true);});
      await page.waitForSelector('#mBody');
      check('update still warns about unfinished swaps',(await page.textContent('#mBody')).includes('Automatic updates wait until every swap is finished.'),theme);
      await page.click('#mCancel');
    }
    if(width===360){
      unlocked=false;await page.evaluate(()=>refresh());
      check('locked wallet keeps actionable swap warning',await page.locator('#uWork').isVisible()&&(await page.textContent('#uWork')).includes('Unlock it and leave it open'),theme);
      await page.screenshot({path:path.join(out,`unlock-${theme}.png`)});
      unlocked=true;
    }
    pending=false;await page.evaluate(()=>refresh());
    check('finished work clears both indicators',!await page.locator('#workHint').isVisible()&&!await page.locator('#workBar').isVisible(),{theme,width});
    await page.close();
  }
  check('no UI errors',pageErrors.length===0,pageErrors);
  check('layout checks never change wallet state',posts.length===0,posts);
  await fs.writeFile(path.join(out,'report.json'),JSON.stringify({reports,failures,pageErrors,posts},null,2));
  console.log(JSON.stringify({balanceCases:reports.length,failures,pageErrors,posts,output:out},null,2));
  assert.deepEqual(failures,[]);
}finally{await browser.close();await new Promise(done=>server.close(done));}
